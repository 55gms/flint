//! One instruction's effect on the verifier's state, and, while emitting,
//! the IR it becomes. Stack entries stay where their value already is (a
//! local, a constant) until an instruction needs them in a register of
//! their own.

use std::rc::Rc;

use flint_swf::abc::Op;

use crate::ir::{Cmp, DefRef, Hit, IC_WAYS, Ic, Instr, MemKind, R, SwitchTable};
use crate::names::{Mn, MnName, MnNs};
use crate::object::{ClassId, Prop, Ty, VtEntry};
use crate::value::Value;
use crate::verify::{Bad, Compiler, E, Loc, ScopeEntry, V, jump, norm};

/// Where a name was found at compile time.
enum Found {
    Local(usize),
    Outer(usize),
    Def(u32, Prop),
    Dyn,
}

fn own(ty: Ty) -> E {
    E { ty, loc: Loc::Own }
}

/// The register an instruction writes, if it only writes that.
fn dest(i: &mut Instr) -> Option<&mut R> {
    use Instr::*;
    Some(match i {
        K(d, _) | KInt(d, _) | KTrue(d) | KFalse(d) | KNull(d) | KUndef(d) | Move(d, _) | AddI(d, ..) | SubI(d, ..)
        | MulI(d, ..) | AddIK(d, ..) | AddN(d, ..) | SubN(d, ..) | MulN(d, ..) | DivN(d, ..) | ModN(d, ..)
        | AddNK(d, ..) | AddAny(d, ..) | Neg(d, _) | NegI(d, _) | BitAnd(d, ..) | BitOr(d, ..) | BitXor(d, ..)
        | Shl(d, ..) | Shr(d, ..) | UShr(d, ..) | BitAndK(d, ..) | ShlK(d, ..) | ShrK(d, ..) | BitNot(d, _)
        | Not(d, _) | Compare(_, d, ..) | ToI(d, _) | ToU(d, _) | ToN(d, _) | ToB(d, _) | ToS(d, _) | CoerceS(d, _)
        | CoerceO(d, _) | Coerce(d, ..) | CoerceLate(d, ..) | AsType(d, ..) | IsType(d, ..) | AsLate(d, ..)
        | IsLate(d, ..) | InstanceOf(d, ..) | In(d, ..) | TypeOf(d, _) | GetSlot(d, ..) | Outer(d, _)
        | FindDef(d, _) | GetDef(d, _) | GetProp(d, ..) | GetElem { d, .. } | Len(d, _) | GetSlotId(d, ..)
        | NewActivation(d) | NewCatch(d, _) | NextName(d, ..) | NextValue(d, ..) | Load(_, d, _) | SignExt(_, d, _)
        | HasNext(d, ..) => d,
        _ => return None,
    })
}

impl Compiler<'_> {
    // Registers

    fn stack_reg(&self, k: usize) -> R {
        (self.locals + self.max_scope + k) as R
    }

    fn scope_reg(&self, k: usize) -> R {
        (self.locals + k) as R
    }

    fn tmp(&self) -> R {
        (self.locals + self.max_scope + self.max_stack) as R
    }

    fn put(&mut self, i: Instr) {
        if self.emit {
            self.code.push(i);
            self.int_result = false;
        }
    }

    /// Writes a constant or copy into a register.
    fn load(&mut self, d: R, l: Loc) {
        let i = match l {
            Loc::Own => return,
            Loc::Reg(r) if r == d => return,
            Loc::Reg(r) => Instr::Move(d, r),
            Loc::Int(i) => Instr::KInt(d, i),
            Loc::Const(k) => Instr::K(d, k),
            Loc::True => Instr::KTrue(d),
            Loc::False => Instr::KFalse(d),
            Loc::Null => Instr::KNull(d),
            Loc::Undef => Instr::KUndef(d),
        };
        self.put(i);
    }

    /// Puts every stack entry into its own register.
    pub(crate) fn flush(&mut self) {
        for k in 0..self.st.stack.len() {
            self.settle(k);
        }
    }

    fn settle(&mut self, k: usize) {
        if !self.emit {
            return;
        }
        let l = self.st.stack[k].loc;
        if l != Loc::Own {
            let d = self.stack_reg(k);
            self.load(d, l);
            self.st.stack[k].loc = Loc::Own;
        }
    }

    fn push(&mut self, e: E) -> V<()> {
        if self.st.stack.len() >= self.max_stack {
            return Err(Bad(1023, "Stack overflow occurred.".into()));
        }
        self.st.stack.push(e);
        Ok(())
    }

    fn pop(&mut self) -> V<E> {
        self.st.stack.pop().ok_or_else(|| Bad(1024, "Stack underflow occurred.".into()))
    }

    /// Pops an operand and the register holding it.
    fn popr(&mut self) -> V<(Ty, R)> {
        let e = self.pop()?;
        let home = self.stack_reg(self.st.stack.len());
        Ok((e.ty, self.reg(e, home)))
    }

    fn reg(&mut self, e: E, home: R) -> R {
        match e.loc {
            Loc::Own => home,
            Loc::Reg(r) => r,
            l => {
                self.load(home, l);
                home
            }
        }
    }

    /// The register the next push goes to.
    fn top(&self) -> R {
        self.stack_reg(self.st.stack.len())
    }

    fn constant(&mut self, v: Value) -> Loc {
        if !self.emit {
            return Loc::Const(0);
        }
        self.consts.push(v);
        Loc::Const(self.consts.len() as u32 - 1)
    }

    fn ty_id(&mut self, t: Ty) -> u32 {
        match self.types.iter().position(|x| *x == t) {
            Some(i) => i as u32,
            None => {
                self.types.push(t);
                self.types.len() as u32 - 1
            }
        }
    }

    fn mn(&self, i: u32) -> V<Rc<Mn>> {
        self.abc.mns.get(i as usize).cloned().ok_or_else(|| Bad(1032, "Cpool index is out of range.".into()))
    }

    fn mn_id(&mut self, i: u32) -> u32 {
        if let Some(k) = self.mn_map.get(&i) {
            return *k;
        }
        self.mns.push(Rc::clone(&self.abc.mns[i as usize]));
        let k = self.mns.len() as u32 - 1;
        self.mn_map.insert(i, k);
        k
    }

    fn ic(&mut self, mn: u32) -> u32 {
        if !self.emit {
            return 0;
        }
        let mn = self.mn_id(mn);
        self.ics.push(Ic { mn, n: 0, entries: [(ClassId(0), Hit::Dynamic); IC_WAYS] });
        self.counts.cached += 1;
        self.ics.len() as u32 - 1
    }

    fn typed(&mut self) {
        self.counts.typed += self.emit as u32;
    }

    fn dynamic(&mut self) {
        self.counts.dynamic += self.emit as u32;
    }

    // Types

    /// The class whose traits a typed receiver has.
    fn class_of_ty(&self, t: Ty) -> Option<ClassId> {
        let k = &self.avm.known;
        Some(match t {
            Ty::Class(c) if c != k.object => c,
            Ty::String => k.string,
            Ty::Int => k.int,
            Ty::Uint => k.uint,
            Ty::Number => k.number,
            Ty::Boolean => k.boolean,
            _ => return None,
        })
    }

    fn is_xml(&self, c: ClassId) -> bool {
        c == self.avm.known.xml || c == self.avm.known.xml_list
    }

    fn lookup(&self, c: ClassId, mn: &Mn) -> Option<Prop> {
        if mn.attr {
            return None;
        }
        let MnName::Name(a) = mn.name else {
            return None;
        };
        match &mn.ns {
            MnNs::Set(s) => self.avm.class(c).find(a, s),
            MnNs::Any => self.avm.class(c).find_any_ns(a),
            MnNs::Runtime => None,
        }
    }

    fn slot_ty(&mut self, c: ClassId, s: u32) -> Ty {
        let t = self.avm.slot_type(c, s).unwrap_or(Ty::Any);
        norm(self.avm, t)
    }

    fn ret_ty(&mut self, e: &VtEntry) -> Ty {
        let t = self.avm.resolve_ty(&e.ret).unwrap_or(Ty::Any);
        norm(self.avm, t)
    }

    fn number_like(t: Ty) -> bool {
        matches!(t, Ty::Int | Ty::Uint | Ty::Number)
    }

    /// Whether a value of type `a` needs no conversion to be a `to`.
    fn fits(&self, a: Ty, to: Ty) -> bool {
        match (a, to) {
            (_, Ty::Any) => true,
            (a, b) if a == b => true,
            (a, Ty::Number) => Self::number_like(a),
            (Ty::Null, Ty::String | Ty::Class(_)) => true,
            (Ty::Class(x), Ty::Class(y)) => self.avm.is_subclass(x, y) || y == self.avm.known.object,
            (Ty::Int | Ty::Uint | Ty::Number | Ty::Boolean | Ty::String, Ty::Class(y)) => y == self.avm.known.object,
            _ => false,
        }
    }

    /// Converts an operand whose own register is `home`.
    fn convert(&mut self, e: E, home: R, to: Ty) -> E {
        if self.fits(e.ty, to) {
            let ty = match (e.ty, to) {
                (_, Ty::Any) => e.ty,
                (Ty::Class(_), Ty::Class(_)) => e.ty,
                (t, Ty::Class(y)) if y == self.avm.known.object && t != Ty::Null => t,
                (_, t) => norm(self.avm, t),
            };
            return E { ty, loc: e.loc };
        }
        if !self.emit {
            return own(norm(self.avm, to));
        }
        match (to, e.loc) {
            (Ty::Int, Loc::Own) if e.ty == Ty::Number && self.int_result => {
                // `convert_i` of an int sum: add as ints.
                if let Some(last) = self.code.last_mut() {
                    let new = match *last {
                        Instr::AddN(d, a, b) if d == home => Some(Instr::AddI(d, a, b)),
                        Instr::SubN(d, a, b) if d == home => Some(Instr::SubI(d, a, b)),
                        Instr::MulN(d, a, b) if d == home => Some(Instr::MulI(d, a, b)),
                        Instr::AddNK(d, a, k) if d == home => Some(Instr::AddIK(d, a, k)),
                        _ => None,
                    };
                    if let Some(n) = new {
                        *last = n;
                        return own(Ty::Int);
                    }
                }
            }
            (Ty::Uint, Loc::Int(i)) if i >= 0 => {
                let l = self.constant(Value::Uint(i as u32));
                return E { ty: Ty::Uint, loc: l };
            }
            _ => {}
        }
        let r = self.reg(e, home);
        let i = match to {
            Ty::Int => Instr::ToI(home, r),
            Ty::Uint => Instr::ToU(home, r),
            Ty::Number => Instr::ToN(home, r),
            Ty::Boolean => Instr::ToB(home, r),
            Ty::String => Instr::CoerceS(home, r),
            Ty::Void => Instr::KUndef(home),
            Ty::Class(c) if c == self.avm.known.object => Instr::CoerceO(home, r),
            t => {
                let k = self.ty_id(t);
                Instr::Coerce(home, r, k)
            }
        };
        self.put(i);
        own(norm(self.avm, to))
    }

    /// Converts the top of the stack.
    fn convert_top(&mut self, to: Ty) -> V<()> {
        let e = self.pop()?;
        let home = self.top();
        let e = self.convert(e, home, to);
        self.push(e)
    }

    // Locals

    fn get_local(&mut self, i: u32) -> V<()> {
        let Some(t) = self.st.locals.get(i as usize).copied() else {
            return Err(Bad(1025, format!("An invalid register {i} was accessed.")));
        };
        if self.emit && !self.written_locals[i as usize] {
            return self.push(E { ty: t, loc: Loc::Undef });
        }
        self.push(E { ty: t, loc: Loc::Reg(i as R) })
    }

    /// Gives entries still reading a local their own copy of it.
    fn free_local(&mut self, i: R) -> bool {
        let mut any = false;
        for k in 0..self.st.stack.len() {
            if self.st.stack[k].loc == Loc::Reg(i) {
                self.settle(k);
                any = true;
            }
        }
        any
    }

    fn set_local(&mut self, i: u32) -> V<()> {
        if i as usize >= self.locals {
            return Err(Bad(1025, format!("An invalid register {i} was accessed.")));
        }
        let e = self.pop()?;
        let home = self.top();
        self.st.locals[i as usize] = e.ty;
        if !self.emit {
            return Ok(());
        }
        let d = i as R;
        if e.loc == Loc::Reg(d) {
            return Ok(());
        }
        // The instruction that made the value can write the local itself,
        // unless an older copy of the local has to be saved first.
        let used = self.st.stack.iter().any(|x| x.loc == Loc::Reg(d));
        if e.loc == Loc::Own && !used && self.code.len() > self.block {
            let keep = self.int_result;
            if let Some(r) = self.code.last_mut().and_then(dest) {
                if *r == home {
                    *r = d;
                    let _ = keep;
                    self.int_result = false;
                    return Ok(());
                }
            }
        }
        self.free_local(d);
        match e.loc {
            Loc::Own => self.put(Instr::Move(d, home)),
            l => self.load(d, l),
        }
        Ok(())
    }

    fn inc_local(&mut self, i: u32, by: i32, int: bool) -> V<()> {
        let Some(t) = self.st.locals.get(i as usize).copied() else {
            return Err(Bad(1025, format!("An invalid register {i} was accessed.")));
        };
        let d = i as R;
        self.free_local(d);
        if int {
            if t != Ty::Int {
                self.put(Instr::ToI(d, d));
            }
            self.put(Instr::AddIK(d, d, by));
            self.st.locals[i as usize] = Ty::Int;
        } else {
            if !Self::number_like(t) {
                self.put(Instr::ToN(d, d));
            }
            self.put(Instr::AddNK(d, d, by));
            self.st.locals[i as usize] = Ty::Number;
        }
        Ok(())
    }

    // Operators

    fn binary(&mut self, f: impl Fn(R, R, R) -> Instr, ret: Ty) -> V<()> {
        let (_, b) = self.popr()?;
        let (_, a) = self.popr()?;
        let d = self.top();
        self.put(f(d, a, b));
        self.push(own(ret))
    }

    fn unary(&mut self, f: impl Fn(R, R) -> Instr, ret: Ty) -> V<()> {
        let (_, a) = self.popr()?;
        let d = self.top();
        self.put(f(d, a));
        self.push(own(ret))
    }

    /// Arithmetic on Numbers, noting when both sides were ints.
    fn arith(&mut self, f: impl Fn(R, R, R) -> Instr) -> V<()> {
        let (tb, b) = self.popr()?;
        let (ta, a) = self.popr()?;
        let d = self.top();
        self.put(f(d, a, b));
        self.int_result = self.emit && ta == Ty::Int && tb == Ty::Int;
        self.push(own(Ty::Number))
    }

    fn add_const(&mut self, by: i32) -> V<()> {
        let (t, a) = self.popr()?;
        let d = self.top();
        let a = if Self::number_like(t) {
            a
        } else {
            self.put(Instr::ToN(d, a));
            d
        };
        self.put(Instr::AddNK(d, a, by));
        self.int_result = self.emit && t == Ty::Int;
        self.push(own(Ty::Number))
    }

    fn add(&mut self) -> V<()> {
        let n = self.st.stack.len();
        if n >= 2 {
            let (a, b) = (self.st.stack[n - 2], self.st.stack[n - 1]);
            if let (true, Ty::Int, Loc::Int(k)) = (Self::number_like(a.ty), b.ty, b.loc) {
                self.pop()?;
                return self.add_const(k);
            }
            if Self::number_like(a.ty) && (Self::number_like(b.ty)) {
                return self.arith(Instr::AddN);
            }
            let ret = if a.ty == Ty::String || b.ty == Ty::String {
                Ty::String
            } else {
                Ty::Any
            };
            return self.binary(Instr::AddAny, ret);
        }
        Err(Bad(1024, "Stack underflow occurred.".into()))
    }

    fn sub(&mut self) -> V<()> {
        if let Some(E { ty: Ty::Int, loc: Loc::Int(k) }) = self.st.stack.last().copied() {
            if k != i32::MIN {
                self.pop()?;
                return self.add_const(-k);
            }
        }
        self.arith(Instr::SubN)
    }

    /// A bitwise operator, with a constant right side folded in.
    fn bits(&mut self, f: fn(R, R, R) -> Instr, k: Option<fn(R, R, i32) -> Instr>) -> V<()> {
        if let (Some(k), Some(E { loc: Loc::Int(v), .. })) = (k, self.st.stack.last().copied()) {
            self.pop()?;
            let (_, a) = self.popr()?;
            let d = self.top();
            self.put(k(d, a, v));
            return self.push(own(Ty::Int));
        }
        self.binary(f, Ty::Int)
    }

    fn compare(&mut self, c: Cmp) -> V<()> {
        self.binary(|d, a, b| Instr::Compare(c, d, a, b), Ty::Boolean)
    }

    fn branch_cmp(&mut self, c: Cmp, t: usize) -> V<()> {
        let (tb, b) = self.popr()?;
        let (ta, a) = self.popr()?;
        self.flush();
        let st = self.st.clone();
        self.emit_branch(c, a, b, ta == Ty::Int && tb == Ty::Int, t);
        if !self.emit {
            self.flow(t, &st)?;
        }
        Ok(())
    }

    fn emit_branch(&mut self, c: Cmp, a: R, b: R, ints: bool, t: usize) {
        let t = t as u32;
        use Instr::*;
        let i = if ints {
            match c {
                Cmp::Lt | Cmp::NotGe => BrLtI(a, b, t),
                Cmp::Le | Cmp::NotGt => BrLeI(a, b, t),
                Cmp::Gt | Cmp::NotLe => BrGtI(a, b, t),
                Cmp::Ge | Cmp::NotLt => BrGeI(a, b, t),
                Cmp::Eq | Cmp::StrictEq => BrEqI(a, b, t),
                Cmp::Ne | Cmp::StrictNe => BrNeI(a, b, t),
            }
        } else {
            match c {
                Cmp::Lt => BrLt(a, b, t),
                Cmp::Le => BrLe(a, b, t),
                Cmp::Gt => BrGt(a, b, t),
                Cmp::Ge => BrGe(a, b, t),
                Cmp::NotLt => BrNotLt(a, b, t),
                Cmp::NotLe => BrNotLe(a, b, t),
                Cmp::NotGt => BrNotGt(a, b, t),
                Cmp::NotGe => BrNotGe(a, b, t),
                Cmp::Eq => BrEq(a, b, t),
                Cmp::Ne => BrNe(a, b, t),
                Cmp::StrictEq => BrSEq(a, b, t),
                Cmp::StrictNe => BrSNe(a, b, t),
            }
        };
        self.put(i);
    }

    fn branch_if(&mut self, when: bool, t: usize) -> V<()> {
        let e = self.pop()?;
        let home = self.top();
        if self.emit {
            let const_truth = match e.loc {
                Loc::Undef | Loc::False | Loc::Null => Some(false),
                Loc::True => Some(true),
                _ => None,
            };
            if let Some(val) = const_truth {
                if val == when {
                    self.flush();
                    self.put(Instr::Jump(t as u32));
                }
                return Ok(());
            }
        }
        if self.emit && e.loc == Loc::Own && self.code.len() > self.block {
            let fused = match self.code.last() {
                Some(Instr::Compare(c, d, a, b)) if *d == home => Some((*c, *a, *b)),
                _ => None,
            };
            // The entries below must be settled before the branch; they
            // may read the same locals, which nothing has changed.
            if let Some((c, a, b)) = fused {
                self.code.pop();
                self.flush();
                let c = if when { c } else { c.negate() };
                self.emit_branch(c, a, b, false, t);
                return Ok(());
            }
            if let Some(Instr::Not(d, a)) = self.code.last().copied() {
                if d == home {
                    self.code.pop();
                    self.flush();
                    self.put(if when { Instr::BrFalse(a, t as u32) } else { Instr::BrTrue(a, t as u32) });
                    return Ok(());
                }
            }
        }
        let r = self.reg(e, home);
        self.flush();
        self.put(if when { Instr::BrTrue(r, t as u32) } else { Instr::BrFalse(r, t as u32) });
        if !self.emit {
            let st = self.st.clone();
            self.flow(t, &st)?;
        }
        Ok(())
    }

    // Names

    fn find(&mut self, i: u32) -> V<Found> {
        let mn = self.mn(i)?;
        if !mn.is_static() || mn.attr {
            return Ok(Found::Dyn);
        }
        for k in (0..self.st.scopes.len()).rev() {
            let s = self.st.scopes[k];
            if s.with {
                return Ok(Found::Dyn);
            }
            if let Some(c) = self.class_of_ty(s.ty) {
                if self.lookup(c, &mn).is_some() {
                    return Ok(Found::Local(k));
                }
            }
        }
        let Some(outer) = &self.outer else {
            return Ok(Found::Dyn);
        };
        for k in (0..outer.len()).rev() {
            if outer[k].with {
                return Ok(Found::Dyn);
            }
            if self.lookup(outer[k].class, &mn).is_some() {
                return Ok(Found::Outer(k));
            }
        }
        let Some(a) = mn.atom() else {
            return Ok(Found::Dyn);
        };
        Ok(match self.avm.find_def(self.abc.domain, a, mn.nss()) {
            Some((s, p)) => Found::Def(s, p),
            None => Found::Dyn,
        })
    }

    fn scope_entry(&mut self, k: usize) -> E {
        let s = self.st.scopes[k];
        if s.this {
            return E { ty: s.ty, loc: Loc::Reg(0) };
        }
        self.scope_read = true;
        E { ty: s.ty, loc: Loc::Reg(self.scope_reg(k)) }
    }

    fn outer_entry(&mut self, k: usize) -> E {
        let d = self.top();
        self.put(Instr::Outer(d, k as u32));
        let ty = self.outer.as_ref().map_or(Ty::Any, |o| Ty::Class(o[k].class));
        own(ty)
    }

    fn def(&mut self, s: u32, slot: Option<u32>) -> u32 {
        if !self.emit {
            return 0;
        }
        self.defs.push(DefRef { script: s, slot, cached: None });
        self.defs.len() as u32 - 1
    }

    /// Pushes the object a name is found on.
    fn push_found(&mut self, i: u32, strict: bool) -> V<()> {
        let e = match self.find(i)? {
            Found::Local(k) => self.scope_entry(k),
            Found::Outer(k) => self.outer_entry(k),
            Found::Def(s, _) => {
                let d = self.top();
                let x = self.def(s, None);
                self.put(Instr::FindDef(d, x));
                let c = self.avm.scripts[s as usize].class;
                own(Ty::Class(c))
            }
            Found::Dyn => {
                let mn = self.mn(i)?;
                self.needs_scopes = true;
                self.dynamic();
                // Run-time name parts are on the stack.
                let parts = runtime_parts(&mn);
                for _ in 0..parts {
                    let e = self.pop()?;
                    let home = self.top();
                    let r = self.reg(e, home);
                    if r != home {
                        self.put(Instr::Move(home, r));
                    }
                }
                let d = self.top();
                let m = if self.emit { self.mn_id(i) } else { 0 };
                self.put(Instr::Find { d, n: self.st.scopes.len() as R, mn: m, strict });
                own(Ty::Any)
            }
        };
        self.push(e)
    }

    fn get_lex(&mut self, i: u32) -> V<()> {
        if let Found::Def(s, Prop::Slot(n)) = self.find(i)? {
            let c = self.avm.scripts[s as usize].class;
            let ty = self.slot_ty(c, n);
            self.typed();
            let d = self.top();
            // Classes that exist already are constants.
            let v = self.avm.scripts[s as usize].global.map(|g| self.avm.heap.get(g).slots[n as usize].clone());
            let fixed = self.avm.class(c).slots[n as usize].is_const;
            if let (true, Some(v @ Value::Obj(_))) = (fixed, v) {
                if self.avm.as_class(&v).is_some() {
                    let loc = self.constant(v);
                    return self.push(E { ty, loc });
                }
            }
            let x = self.def(s, Some(n));
            self.put(Instr::GetDef(d, x));
            return self.push(own(ty));
        }
        self.push_found(i, true)?;
        self.get_property(i)
    }

    /// Moves the entries from `k` up into their own registers (call
    /// windows).
    fn settle_from(&mut self, k: usize) {
        for i in k..self.st.stack.len() {
            self.settle(i);
        }
    }

    fn need(&self, n: usize) -> V<usize> {
        self.st.stack.len().checked_sub(n).ok_or_else(|| Bad(1024, "Stack underflow occurred.".into()))
    }

    fn get_property(&mut self, i: u32) -> V<()> {
        let mn = self.mn(i)?;
        if !mn.is_static() {
            return self.get_runtime(i, &mn);
        }
        let k = self.need(1)?;
        let ty = self.st.stack[k].ty;
        if let Some(c) = self.class_of_ty(ty).filter(|c| !self.is_xml(*c)) {
            match self.lookup(c, &mn) {
                Some(Prop::Slot(s)) => {
                    let t = self.slot_ty(c, s);
                    self.typed();
                    return self.unary(|d, a| Instr::GetSlot(d, a, s), t);
                }
                Some(Prop::Accessor { get: Some(g), .. }) => {
                    let e = self.avm.class(c).vtable[g as usize].clone();
                    let t = self.ret_ty(&e);
                    self.typed();
                    let kn = &self.avm.known;
                    if mn.atom() == Some(self.avm.atoms.length)
                        && (c == kn.array || c == kn.string || self.avm.class(c).elem.is_some())
                    {
                        return self.unary(Instr::Len, t);
                    }
                    if self.avm.class(c).interface {
                        let ic = self.ic(i);
                        return self.unary(|d, a| Instr::GetProp(d, a, ic), t);
                    }
                    self.settle_from(k);
                    self.pop()?;
                    let s = self.top();
                    self.call_entry(s, 0, g, &e);
                    return self.push(own(t));
                }
                _ => {}
            }
        }
        let ic = self.ic(i);
        self.unary(|d, a| Instr::GetProp(d, a, ic), Ty::Any)
    }

    /// A call through the vtable, or straight to the function when nothing
    /// can override it.
    fn call_entry(&mut self, s: R, n: usize, disp: u32, e: &VtEntry) {
        if !self.emit {
            return;
        }
        if e.fixed {
            self.fns.push(e.clone());
            let f = self.fns.len() as u32 - 1;
            self.put(Instr::CallFn { s, n: n as u16, f });
        } else {
            self.put(Instr::CallVirt { s, n: n as u16, disp });
        }
    }

    /// The element type of `o[i]` for a collection of known class, if the
    /// name really is an index.
    fn elem_ty(&self, t: Ty) -> Option<Ty> {
        let Ty::Class(c) = t else {
            return None;
        };
        if let Some(e) = self.avm.class(c).elem {
            return Some(norm(self.avm, e));
        }
        (c == self.avm.known.array).then_some(Ty::Any)
    }

    fn get_runtime(&mut self, i: u32, mn: &Mn) -> V<()> {
        let m = if self.emit { self.mn_id(i) } else { 0 };
        if mn.name == MnName::Runtime && mn.ns != MnNs::Runtime {
            let (ti, ri) = self.popr()?;
            let (to, ro) = self.popr()?;
            let d = self.top();
            let e = self.elem_ty(to).filter(|_| Self::number_like(ti));
            if e.is_some() { self.typed() } else { self.dynamic() }
            if mn.attr {
                // `x.@[name]`: the general path reads both from the stack.
                let s = d;
                if ro != s {
                    self.put(Instr::Move(s, ro));
                }
                if ri != s + 1 {
                    self.put(Instr::Move(s + 1, ri));
                }
                self.put(Instr::GetRt { s, mn: m });
            } else {
                self.put(Instr::GetElem { d, o: ro, i: ri, mn: m });
            }
            return self.push(own(e.unwrap_or(Ty::Any)));
        }
        let n = runtime_parts(mn) + 1;
        let k = self.need(n)?;
        self.settle_from(k);
        self.st.stack.truncate(k);
        self.dynamic();
        let s = self.top();
        self.put(Instr::GetRt { s, mn: m });
        self.push(own(Ty::Any))
    }

    fn set_property(&mut self, i: u32, init: bool) -> V<()> {
        let mn = self.mn(i)?;
        let v = self.pop()?;
        let vhome = self.top();
        if !mn.is_static() {
            let m = if self.emit { self.mn_id(i) } else { 0 };
            if mn.name == MnName::Runtime && mn.ns != MnNs::Runtime && !mn.attr {
                let rv = self.reg(v, vhome);
                let (ti, ri) = self.popr()?;
                let (to, ro) = self.popr()?;
                if self.elem_ty(to).is_some() && Self::number_like(ti) { self.typed() } else { self.dynamic() }
                self.put(Instr::SetElem { o: ro, i: ri, v: rv, mn: m });
                return Ok(());
            }
            let rv = self.reg(v, vhome);
            let n = runtime_parts(&mn) + 1;
            let k = self.need(n)?;
            self.settle_from(k);
            self.st.stack.truncate(k);
            self.dynamic();
            let s = self.top();
            self.put(Instr::SetRt { s, v: rv, mn: m });
            return Ok(());
        }
        let k = self.need(1)?;
        let ty = self.st.stack[k].ty;
        if let Some(c) = self.class_of_ty(ty).filter(|c| !self.is_xml(*c)) {
            match self.lookup(c, &mn) {
                Some(Prop::Slot(s)) => {
                    let is_const = self.avm.class(c).slots[s as usize].is_const;
                    let t = self.avm.slot_type(c, s);
                    if let (Some(t), true) = (t, !is_const || init) {
                        let v = self.convert(v, vhome, t);
                        let rv = self.reg(v, vhome);
                        let (_, ro) = self.popr()?;
                        self.typed();
                        self.put(Instr::SetSlot(ro, s, rv));
                        return Ok(());
                    }
                }
                Some(Prop::Accessor { set: Some(g), .. }) if !self.avm.class(c).interface => {
                    let e = self.avm.class(c).vtable[g as usize].clone();
                    self.settle_from(k);
                    self.load_to(v, vhome);
                    self.typed();
                    self.pop()?;
                    let s = self.top();
                    self.call_entry(s, 1, g, &e);
                    return Ok(());
                }
                _ => {}
            }
        }
        let rv = self.reg(v, vhome);
        let (_, ro) = self.popr()?;
        let ic = self.ic(i);
        self.put(if init { Instr::InitProp(ro, rv, ic) } else { Instr::SetProp(ro, rv, ic) });
        Ok(())
    }

    fn load_to(&mut self, e: E, home: R) {
        let r = self.reg(e, home);
        if r != home {
            self.put(Instr::Move(home, r));
        }
    }

    fn call_property(&mut self, i: u32, argc: u32, lex: bool, keep: bool) -> V<()> {
        let mn = self.mn(i)?;
        let argc = argc as usize;
        let parts = runtime_parts(&mn);
        let k = self.need(argc + parts + 1)?;
        let mut ret = Ty::Any;
        if parts > 0 {
            self.settle_from(k);
            self.st.stack.truncate(k);
            let s = self.top();
            self.dynamic();
            let m = if self.emit { self.mn_id(i) } else { 0 };
            self.put(Instr::CallRt { s, n: argc as u16, mn: m });
            if keep {
                self.push(own(ret))?;
            }
            return Ok(());
        }
        let ty = self.st.stack[k].ty;
        let class = self.class_of_ty(ty);
        let found = class.and_then(|c| self.lookup(c, &mn).map(|p| (c, p)));
        if let Some((c, p)) = found {
            match p {
                Prop::Method(d) => {
                    let e = self.avm.class(c).vtable[d as usize].clone();
                    ret = self.ret_ty(&e);
                    if !self.avm.class(c).interface {
                        self.typed();
                        self.settle_from(k);
                        self.st.stack.truncate(k);
                        let s = self.top();
                        self.call_entry(s, argc, d, &e);
                        if keep {
                            self.push(own(ret))?;
                        }
                        return Ok(());
                    }
                }
                // `Class(x)` on a script's global or a class's constant.
                Prop::Slot(sl) if argc == 1 => {
                    if let Ty::Class(m) = self.slot_ty(c, sl) {
                        if let Some(t) = self.avm.class(m).meta_of {
                            let kn = self.avm.known;
                            let to = self.avm.class_ty(t);
                            let cast = match to {
                                Ty::Int | Ty::Uint | Ty::Number | Ty::Boolean => true,
                                Ty::String => true,
                                Ty::Class(t) => {
                                    t != kn.object && self.avm.class(t).call.is_none() && !self.avm.class(t).interface
                                }
                                _ => false,
                            };
                            if cast {
                                self.typed();
                                let v = self.pop()?;
                                let vhome = self.top();
                                let rv = self.reg(v, vhome);
                                self.pop()?;
                                let home = self.top();
                                // String(null) is "null", unlike a coercion.
                                let e = if to == Ty::String {
                                    self.put(Instr::ToS(home, rv));
                                    own(Ty::String)
                                } else {
                                    let e = E { ty: v.ty, loc: Loc::Reg(rv) };
                                    if rv == vhome {
                                        self.put(Instr::Move(home, rv));
                                        self.convert(own(v.ty), home, to)
                                    } else {
                                        self.convert(e, home, to)
                                    }
                                };
                                if keep {
                                    self.push(e)?;
                                }
                                return Ok(());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.settle_from(k);
        self.st.stack.truncate(k);
        let s = self.top();
        let ic = self.ic(i);
        self.put(if lex {
            Instr::CallLex { s, n: argc as u16, ic }
        } else {
            Instr::CallProp { s, n: argc as u16, ic }
        });
        if keep {
            self.push(own(ret))?;
        }
        Ok(())
    }

    fn construct_prop(&mut self, i: u32, argc: u32) -> V<()> {
        let mn = self.mn(i)?;
        let argc = argc as usize;
        let parts = runtime_parts(&mn);
        let k = self.need(argc + parts + 1)?;
        let ty = self.st.stack[k].ty;
        let mut ret = Ty::Any;
        if parts == 0 {
            if let Some(c) = self.class_of_ty(ty) {
                if let Some(Prop::Slot(s)) = self.lookup(c, &mn) {
                    if let Ty::Class(m) = self.slot_ty(c, s) {
                        if let Some(t) = self.avm.class(m).meta_of {
                            let t = self.avm.class_ty(t);
                            ret = norm(self.avm, t);
                        }
                    }
                }
            }
        }
        self.settle_from(k);
        self.st.stack.truncate(k);
        let s = self.top();
        if parts > 0 {
            self.dynamic();
            let m = if self.emit { self.mn_id(i) } else { 0 };
            self.put(Instr::ConstructRt { s, n: argc as u16, mn: m });
        } else {
            let ic = self.ic(i);
            self.put(Instr::ConstructProp { s, n: argc as u16, ic });
        }
        self.push(own(ret))
    }

    fn base(&self) -> Option<ClassId> {
        self.avm.class(self.owner?).super_class
    }

    fn get_super(&mut self, i: u32) -> V<()> {
        let mn = self.mn(i)?;
        let k = self.need(1)?;
        if let Some(b) = self.base() {
            match self.lookup(b, &mn) {
                Some(Prop::Slot(s)) => {
                    let t = self.slot_ty(b, s);
                    return self.unary(|d, a| Instr::GetSlot(d, a, s), t);
                }
                Some(Prop::Accessor { get: Some(g), .. }) => {
                    let mut e = self.avm.class(b).vtable[g as usize].clone();
                    e.fixed = true;
                    let t = self.ret_ty(&e);
                    self.typed();
                    self.settle_from(k);
                    self.pop()?;
                    let s = self.top();
                    self.call_entry(s, 0, g, &e);
                    return self.push(own(t));
                }
                _ => {}
            }
        }
        self.get_property(i)
    }

    fn set_super(&mut self, i: u32) -> V<()> {
        let mn = self.mn(i)?;
        let k = self.need(2)?;
        if let Some(Prop::Accessor { set: Some(g), .. }) = self.base().and_then(|b| self.lookup(b, &mn)) {
            let mut e = self.avm.class(self.base().unwrap_or_default()).vtable[g as usize].clone();
            e.fixed = true;
            self.typed();
            self.settle_from(k);
            self.st.stack.truncate(k);
            let s = self.top();
            self.call_entry(s, 1, g, &e);
            return Ok(());
        }
        self.set_property(i, false)
    }

    fn call_super(&mut self, i: u32, argc: u32, keep: bool) -> V<()> {
        let mn = self.mn(i)?;
        let k = self.need(argc as usize + 1 + runtime_parts(&mn))?;
        if let Some(b) = self.base() {
            if let Some(Prop::Method(d)) = self.lookup(b, &mn) {
                let mut e = self.avm.class(b).vtable[d as usize].clone();
                e.fixed = true;
                let t = self.ret_ty(&e);
                self.typed();
                self.settle_from(k);
                self.st.stack.truncate(k);
                let s = self.top();
                self.call_entry(s, argc as usize, d, &e);
                if keep {
                    self.push(own(t))?;
                }
                return Ok(());
            }
        }
        // Prototype methods of the base (`super.toString()`).
        self.call_property(i, argc, false, keep)
    }

    fn slot_index(&self, t: Ty, id: u32) -> Option<(ClassId, u32)> {
        let Ty::Class(c) = t else {
            return None;
        };
        let s = *self.avm.class(c).slot_ids.get((id as usize).checked_sub(1)?)?;
        (s != u32::MAX).then_some((c, s))
    }

    fn global_entry(&mut self) -> V<E> {
        if self.outer.as_ref().is_none_or(|o| !o.is_empty()) {
            return Ok(match self.outer {
                Some(_) => self.outer_entry(0),
                None => {
                    let d = self.top();
                    self.put(Instr::Outer(d, 0));
                    own(Ty::Any)
                }
            });
        }
        if self.st.scopes.is_empty() {
            return Err(Bad(1019, "Getscopeobject  is out of bounds.".into()));
        }
        Ok(self.scope_entry(0))
    }

    fn push_scope(&mut self, with: bool) -> V<()> {
        let e = self.pop()?;
        let home = self.top();
        let k = self.st.scopes.len();
        if k >= self.max_scope {
            return Err(Bad(1017, "Scope stack overflow occurred.".into()));
        }
        let this = self.this_fixed && e.loc == Loc::Reg(0);
        let d = self.scope_reg(k);
        if self.emit {
            let r = self.reg(e, home);
            self.scope_moves.push((self.code.len(), this));
            self.put(Instr::Move(d, r));
            // Setting a local must not retarget this copy.
            self.block = self.code.len();
        }
        self.st.scopes.push(ScopeEntry { ty: e.ty, with, this });
        Ok(())
    }

    fn mem_load(&mut self, k: MemKind) -> V<()> {
        let t = if matches!(k, MemKind::F32 | MemKind::F64) { Ty::Number } else { Ty::Int };
        self.unary(|d, a| Instr::Load(k, d, a), t)
    }

    fn mem_store(&mut self, k: MemKind) -> V<()> {
        let (_, a) = self.popr()?;
        let (_, v) = self.popr()?;
        self.put(Instr::Store(k, v, a));
        Ok(())
    }

    /// Applies one op. False when control does not reach the next one.
    pub(crate) fn step(&mut self, i: usize, op: &Op) -> V<bool> {
        let next = self.ops[i].2;
        let object = Ty::Class(self.avm.known.object);
        macro_rules! br {
            ($o:expr) => {
                self.at.get(jump(next, *$o)).ok_or_else(|| {
                    Bad(1021, "At least one branch target was not on a valid instruction in the method.".into())
                })?
            };
        }
        match op {
            Op::Nop | Op::Label | Op::Bkpt | Op::Timestamp | Op::DebugLine(_) | Op::DebugFile(_) | Op::BkptLine(_)
            | Op::Debug { .. } | Op::Dxns(_) => {}
            Op::DxnsLate => {
                self.pop()?;
            }
            Op::Throw => {
                let (_, r) = self.popr()?;
                self.put(Instr::Throw(r));
                return Ok(false);
            }
            Op::ReturnVoid => {
                self.put(Instr::ReturnVoid);
                return Ok(false);
            }
            Op::ReturnValue => {
                let e = self.pop()?;
                let home = self.top();
                if self.ret == Ty::Void || self.is_ctor {
                    self.put(Instr::ReturnVoid);
                    return Ok(false);
                }
                let e = self.convert(e, home, self.ret);
                let r = self.reg(e, home);
                self.put(Instr::Return(r));
                return Ok(false);
            }
            Op::Jump(o) => {
                let t = br!(o);
                self.flush();
                if self.emit {
                    self.put(Instr::Jump(t as u32));
                } else {
                    let st = self.st.clone();
                    self.flow(t, &st)?;
                }
                return Ok(false);
            }
            Op::IfTrue(o) => self.branch_if(true, br!(o))?,
            Op::IfFalse(o) => self.branch_if(false, br!(o))?,
            Op::IfEq(o) => self.branch_cmp(Cmp::Eq, br!(o))?,
            Op::IfNe(o) => self.branch_cmp(Cmp::Ne, br!(o))?,
            Op::IfLt(o) => self.branch_cmp(Cmp::Lt, br!(o))?,
            Op::IfLe(o) => self.branch_cmp(Cmp::Le, br!(o))?,
            Op::IfGt(o) => self.branch_cmp(Cmp::Gt, br!(o))?,
            Op::IfGe(o) => self.branch_cmp(Cmp::Ge, br!(o))?,
            Op::IfNLt(o) => self.branch_cmp(Cmp::NotLt, br!(o))?,
            Op::IfNLe(o) => self.branch_cmp(Cmp::NotLe, br!(o))?,
            Op::IfNGt(o) => self.branch_cmp(Cmp::NotGt, br!(o))?,
            Op::IfNGe(o) => self.branch_cmp(Cmp::NotGe, br!(o))?,
            Op::IfStrictEq(o) => self.branch_cmp(Cmp::StrictEq, br!(o))?,
            Op::IfStrictNe(o) => self.branch_cmp(Cmp::StrictNe, br!(o))?,
            Op::LookupSwitch { default, cases } => {
                self.convert_top(Ty::Int)?;
                let (_, r) = self.popr()?;
                self.flush();
                let pos = self.ops[i].0;
                let mut t = SwitchTable::default();
                for (k, o) in [default].into_iter().chain(cases).enumerate() {
                    let x = self.at.get(jump(pos, *o)).ok_or_else(|| {
                        Bad(1021, "At least one branch target was not on a valid instruction in the method.".into())
                    })?;
                    if k == 0 {
                        t.default = x as u32;
                    } else {
                        t.cases.push(x as u32);
                    }
                    if !self.emit {
                        let st = self.st.clone();
                        self.flow(x, &st)?;
                    }
                }
                if self.emit {
                    self.switches.push(t);
                    self.put(Instr::Switch(r, self.switches.len() as u32 - 1));
                }
                return Ok(false);
            }
            // Constants
            Op::PushNull => self.push(E { ty: Ty::Null, loc: Loc::Null })?,
            Op::PushUndefined => self.push(E { ty: Ty::Void, loc: Loc::Undef })?,
            Op::PushTrue => self.push(E { ty: Ty::Boolean, loc: Loc::True })?,
            Op::PushFalse => self.push(E { ty: Ty::Boolean, loc: Loc::False })?,
            Op::PushNan => {
                let loc = self.constant(Value::Number(f64::NAN));
                self.push(E { ty: Ty::Number, loc })?;
            }
            Op::PushByte(b) => self.push(E { ty: Ty::Int, loc: Loc::Int(*b as i32) })?,
            Op::PushShort(b) => self.push(E { ty: Ty::Int, loc: Loc::Int(*b as i16 as i32) })?,
            Op::PushInt(k) => {
                let v = self.abc.file.pool.ints.get(*k as usize).copied().unwrap_or(0);
                self.push(E { ty: Ty::Int, loc: Loc::Int(v) })?;
            }
            Op::PushUint(k) => {
                let v = self.abc.file.pool.uints.get(*k as usize).copied().unwrap_or(0);
                let loc = self.constant(Value::Uint(v));
                self.push(E { ty: Ty::Uint, loc })?;
            }
            Op::PushDouble(k) => {
                let v = self.abc.file.pool.doubles.get(*k as usize).copied().unwrap_or(f64::NAN);
                let loc = self.constant(Value::Number(v));
                self.push(E { ty: Ty::Number, loc })?;
            }
            Op::PushString(k) => {
                let a = self.abc.strings.get(*k as usize).copied().unwrap_or(crate::names::Atom(0));
                let v = Value::Str(self.avm.names.str(a).clone());
                let loc = self.constant(v);
                self.push(E { ty: Ty::String, loc })?;
            }
            Op::PushNamespace(k) => {
                let ns = self.abc.ns.get(*k as usize).copied().unwrap_or(crate::names::PUBLIC);
                let loc = if self.emit {
                    let v = crate::builtins::xml::namespace_value(self.avm, ns);
                    if let Value::Obj(o) = &v {
                        self.avm.roots.push(*o);
                    }
                    self.constant(v)
                } else {
                    Loc::Own
                };
                let t = Ty::Class(self.avm.known.namespace);
                self.push(E { ty: t, loc })?;
            }
            // Stack
            Op::Pop => {
                let e = self.pop()?;
                if self.emit && e.loc == Loc::Own && self.code.len() > self.block {
                    let reg = self.top();
                    if matches!(self.code.last(), Some(Instr::NewFunction { d, .. }) if *d == reg) {
                        self.code.pop();
                    }
                }
            }
            Op::Dup => {
                let e = self.pop()?;
                let home = self.top();
                self.push(e)?;
                let d = self.top();
                if e.loc == Loc::Own {
                    self.put(Instr::Move(d, home));
                }
                self.push(e)?;
            }
            Op::Swap => {
                let b = self.pop()?;
                let a = self.pop()?;
                let ra = self.top();
                let rb = ra + 1;
                if self.emit {
                    match (a.loc == Loc::Own, b.loc == Loc::Own) {
                        (true, true) => {
                            let t = self.tmp();
                            self.put(Instr::Move(t, ra));
                            self.put(Instr::Move(ra, rb));
                            self.put(Instr::Move(rb, t));
                        }
                        (true, false) => self.put(Instr::Move(rb, ra)),
                        (false, true) => self.put(Instr::Move(ra, rb)),
                        _ => {}
                    }
                    self.block = self.code.len();
                }
                self.push(b)?;
                self.push(a)?;
            }
            // Scopes
            Op::PushScope => self.push_scope(false)?,
            Op::PushWith => self.push_scope(true)?,
            Op::PopScope => {
                if self.st.scopes.pop().is_none() {
                    return Err(Bad(1018, "Scope stack underflow occurred.".into()));
                }
                // Entries read from that scope register keep their value.
                let r = self.scope_reg(self.st.scopes.len());
                self.free_local(r);
            }
            Op::GetScopeObject(k) => {
                if *k as usize >= self.st.scopes.len() {
                    return Err(Bad(1019, format!("Getscopeobject {k} is out of bounds.")));
                }
                let e = self.scope_entry(*k as usize);
                self.push(e)?;
            }
            Op::GetOuterScope(k) => {
                if self.outer.as_ref().is_some_and(|o| *k as usize >= o.len()) {
                    return Err(Bad(1019, format!("Getscopeobject {k} is out of bounds.")));
                }
                let e = self.outer_entry(*k as usize);
                self.push(e)?;
            }
            Op::GetGlobalScope => {
                let e = self.global_entry()?;
                self.push(e)?;
            }
            Op::NewActivation => {
                let Some(a) = self.activation else {
                    return Err(Bad(1113, "OP_newactivation used in method without NEED_ACTIVATION flag.".into()));
                };
                let d = self.top();
                self.put(Instr::NewActivation(d));
                self.push(own(Ty::Class(a)))?;
            }
            Op::NewCatch(k) => {
                let c = match self.catches.get(k) {
                    Some(c) => *c,
                    None => {
                        let traits: Vec<flint_swf::abc::Trait> = match self.body.exceptions.get(*k as usize) {
                            Some(x) if x.var_name != 0 => vec![flint_swf::abc::Trait {
                                name: x.var_name,
                                kind: flint_swf::abc::TraitKind::Slot { slot_id: 1, type_name: x.exc_type, value: None },
                                attributes: 0,
                                metadata: Vec::new(),
                            }],
                            _ => Vec::new(),
                        };
                        let abc = Rc::clone(&self.abc);
                        let c = self.avm.scope_class(&abc, &traits, "catch");
                        self.catches.insert(*k, c);
                        c
                    }
                };
                let d = self.top();
                self.put(Instr::NewCatch(d, c.0));
                self.push(own(Ty::Class(c)))?;
            }
            // Locals
            Op::GetLocal(k) => self.get_local(*k)?,
            Op::GetLocal0 => self.get_local(0)?,
            Op::GetLocal1 => self.get_local(1)?,
            Op::GetLocal2 => self.get_local(2)?,
            Op::GetLocal3 => self.get_local(3)?,
            Op::SetLocal(k) => self.set_local(*k)?,
            Op::SetLocal0 => self.set_local(0)?,
            Op::SetLocal1 => self.set_local(1)?,
            Op::SetLocal2 => self.set_local(2)?,
            Op::SetLocal3 => self.set_local(3)?,
            Op::Kill(k) => {
                if *k as usize >= self.locals {
                    return Err(Bad(1025, format!("An invalid register {k} was accessed.")));
                }
                self.free_local(*k as R);
                self.put(Instr::KUndef(*k as R));
                self.st.locals[*k as usize] = Ty::Void;
            }
            Op::IncLocal(k) => self.inc_local(*k, 1, false)?,
            Op::DecLocal(k) => self.inc_local(*k, -1, false)?,
            Op::IncLocalI(k) => self.inc_local(*k, 1, true)?,
            Op::DecLocalI(k) => self.inc_local(*k, -1, true)?,
            // Arithmetic
            Op::Add => self.add()?,
            Op::Subtract => self.sub()?,
            Op::Multiply => self.arith(Instr::MulN)?,
            Op::Divide => self.binary(Instr::DivN, Ty::Number)?,
            Op::Modulo => self.binary(Instr::ModN, Ty::Number)?,
            Op::Negate => self.unary(Instr::Neg, Ty::Number)?,
            Op::Increment => self.add_const(1)?,
            Op::Decrement => self.add_const(-1)?,
            Op::IncrementI | Op::DecrementI => {
                self.convert_top(Ty::Int)?;
                let by = if matches!(op, Op::IncrementI) { 1 } else { -1 };
                self.unary(|d, a| Instr::AddIK(d, a, by), Ty::Int)?;
            }
            Op::NegateI => {
                self.convert_top(Ty::Int)?;
                self.unary(Instr::NegI, Ty::Int)?;
            }
            Op::AddI | Op::SubtractI | Op::MultiplyI => {
                // The slow paths of these take any operands.
                let f = match op {
                    Op::AddI => Instr::AddI,
                    Op::SubtractI => Instr::SubI,
                    _ => Instr::MulI,
                };
                self.binary(f, Ty::Int)?;
            }
            Op::BitAnd => self.bits(Instr::BitAnd, Some(Instr::BitAndK))?,
            Op::BitOr => self.bits(Instr::BitOr, None)?,
            Op::BitXor => self.bits(Instr::BitXor, None)?,
            Op::LShift => self.bits(Instr::Shl, Some(Instr::ShlK))?,
            Op::RShift => self.bits(Instr::Shr, Some(Instr::ShrK))?,
            Op::URShift => self.binary(Instr::UShr, Ty::Uint)?,
            Op::BitNot => self.unary(Instr::BitNot, Ty::Int)?,
            Op::Not => {
                if self.emit {
                    if let Some(top) = self.st.stack.last() {
                        let folded = match top.loc {
                            Loc::Undef | Loc::False | Loc::Null => Some(Loc::True),
                            Loc::True => Some(Loc::False),
                            _ => None,
                        };
                        if let Some(loc) = folded {
                            self.pop()?;
                            self.push(E { ty: Ty::Boolean, loc })?;
                            return Ok(true);
                        }
                    }
                }
                self.unary(Instr::Not, Ty::Boolean)?;
            }
            Op::Equals => self.compare(Cmp::Eq)?,
            Op::StrictEquals => self.compare(Cmp::StrictEq)?,
            Op::LessThan => self.compare(Cmp::Lt)?,
            Op::LessEquals => self.compare(Cmp::Le)?,
            Op::GreaterThan => self.compare(Cmp::Gt)?,
            Op::GreaterEquals => self.compare(Cmp::Ge)?,
            // Conversions
            Op::ConvertI | Op::CoerceI => self.convert_top(Ty::Int)?,
            Op::ConvertU | Op::CoerceU => self.convert_top(Ty::Uint)?,
            Op::ConvertD | Op::CoerceD => self.convert_top(Ty::Number)?,
            Op::ConvertB | Op::CoerceB => self.convert_top(Ty::Boolean)?,
            Op::CoerceS => self.convert_top(Ty::String)?,
            Op::ConvertS => {
                let e = self.st.stack.last().copied();
                if !(matches!(e, Some(E { ty: Ty::String, loc: Loc::Const(_) }))) {
                    self.unary(Instr::ToS, Ty::String)?;
                }
            }
            Op::CoerceA => {}
            Op::CoerceO => self.convert_top(object)?,
            Op::ConvertO => {
                let k = self.need(1)?;
                let e = self.st.stack[k];
                let r = match e.loc {
                    Loc::Own => self.stack_reg(k),
                    Loc::Reg(r) => r,
                    _ => {
                        self.settle(k);
                        self.stack_reg(k)
                    }
                };
                self.put(Instr::CheckNull(r));
            }
            Op::Coerce(k) => {
                let abc = Rc::clone(&self.abc);
                match self.avm.type_of_mn(&abc, *k) {
                    Some(t) => self.convert_top(t)?,
                    None => {
                        let m = *k;
                        self.unary(|d, a| Instr::CoerceLate(d, a, m), Ty::Any)?;
                    }
                }
            }
            Op::AsType(k) => {
                let abc = Rc::clone(&self.abc);
                match self.avm.type_of_mn(&abc, *k) {
                    Some(t) => {
                        let id = self.ty_id(t);
                        let r = match t {
                            Ty::Class(_) | Ty::String => norm(self.avm, t),
                            _ => Ty::Any,
                        };
                        self.unary(|d, a| Instr::AsType(d, a, id), r)?;
                    }
                    None => {
                        self.pop()?;
                        self.push(E { ty: Ty::Null, loc: Loc::Null })?;
                    }
                }
            }
            Op::IsType(k) => {
                let abc = Rc::clone(&self.abc);
                match self.avm.type_of_mn(&abc, *k) {
                    Some(t) => {
                        let id = self.ty_id(t);
                        self.unary(|d, a| Instr::IsType(d, a, id), Ty::Boolean)?;
                    }
                    None => {
                        self.pop()?;
                        self.push(E { ty: Ty::Boolean, loc: Loc::False })?;
                    }
                }
            }
            Op::AsTypeLate => {
                // `x as T` with T a known class keeps the type.
                let n = self.need(1)?;
                let t = match self.st.stack[n].ty {
                    Ty::Class(m) => self.avm.class(m).meta_of.map(|c| self.avm.class_ty(c)),
                    _ => None,
                };
                let r = match t {
                    Some(t @ (Ty::Class(_) | Ty::String)) => norm(self.avm, t),
                    _ => Ty::Any,
                };
                self.binary(Instr::AsLate, r)?;
            }
            Op::IsTypeLate => self.binary(Instr::IsLate, Ty::Boolean)?,
            Op::InstanceOf => self.binary(Instr::InstanceOf, Ty::Boolean)?,
            Op::In => self.binary(Instr::In, Ty::Boolean)?,
            Op::TypeOf => self.unary(Instr::TypeOf, Ty::String)?,
            Op::EscXElem => self.unary(Instr::EscElem, Ty::String)?,
            Op::EscXAttr => self.unary(Instr::EscAttr, Ty::String)?,
            Op::CheckFilter => {
                let k = self.need(1)?;
                self.settle(k);
                let r = self.stack_reg(k);
                self.put(Instr::CheckFilter(r));
            }
            // Names and properties
            Op::FindPropStrict(k) => self.push_found(*k, true)?,
            Op::FindProperty(k) => self.push_found(*k, false)?,
            Op::FindDef(k) => self.push_found(*k, true)?,
            Op::GetLex(k) => self.get_lex(*k)?,
            Op::GetProperty(k) => self.get_property(*k)?,
            Op::SetProperty(k) => self.set_property(*k, false)?,
            Op::InitProperty(k) => self.set_property(*k, true)?,
            Op::GetSuper(k) => self.get_super(*k)?,
            Op::SetSuper(k) => self.set_super(*k)?,
            Op::DeleteProperty(k) => {
                let mn = self.mn(*k)?;
                let n = runtime_parts(&mn) + 1;
                let at = self.need(n)?;
                self.settle_from(at);
                self.st.stack.truncate(at);
                self.dynamic();
                let m = if self.emit { self.mn_id(*k) } else { 0 };
                let s = self.top();
                self.put(Instr::Delete { d: s, s, mn: m });
                self.push(own(Ty::Boolean))?;
            }
            Op::GetDescendants(k) => {
                let mn = self.mn(*k)?;
                let at = self.need(runtime_parts(&mn) + 1)?;
                self.settle_from(at);
                self.st.stack.truncate(at);
                let m = if self.emit { self.mn_id(*k) } else { 0 };
                let s = self.top();
                self.put(Instr::Descend { s, mn: m });
                self.push(own(Ty::Any))?;
            }
            Op::GetSlot(k) => {
                let n = self.need(1)?;
                let t = self.st.stack[n].ty;
                self.typed();
                match self.slot_index(t, *k) {
                    Some((c, s)) => {
                        let t = self.slot_ty(c, s);
                        self.unary(|d, a| Instr::GetSlot(d, a, s), t)?;
                    }
                    None => {
                        let k = *k;
                        self.unary(|d, a| Instr::GetSlotId(d, a, k), Ty::Any)?;
                    }
                }
            }
            Op::SetSlot(k) => {
                let v = self.pop()?;
                let vhome = self.top();
                let n = self.need(1)?;
                let t = self.st.stack[n].ty;
                self.typed();
                let known = self.slot_index(t, *k).and_then(|(c, s)| self.avm.slot_type(c, s).map(|t| (s, t)));
                match known {
                    Some((s, t)) => {
                        let v = self.convert(v, vhome, t);
                        let rv = self.reg(v, vhome);
                        let (_, o) = self.popr()?;
                        self.put(Instr::SetSlot(o, s, rv));
                    }
                    None => {
                        let rv = self.reg(v, vhome);
                        let (_, o) = self.popr()?;
                        self.put(Instr::SetSlotId(o, *k, rv));
                    }
                }
            }
            Op::GetGlobalSlot(k) => {
                let e = self.global_entry()?;
                self.push(e)?;
                return self.step(i, &Op::GetSlot(*k));
            }
            Op::SetGlobalSlot(k) => {
                let mut v = self.pop()?;
                if v.loc == Loc::Own {
                    // The global goes under the value.
                    let (t, home) = (self.tmp(), self.top());
                    self.put(Instr::Move(t, home));
                    v.loc = Loc::Reg(t);
                }
                let e = self.global_entry()?;
                self.push(e)?;
                self.push(v)?;
                return self.step(i, &Op::SetSlot(*k));
            }
            // Calls
            Op::CallProperty(k, n) => self.call_property(*k, *n, false, true)?,
            Op::CallPropVoid(k, n) => self.call_property(*k, *n, false, false)?,
            Op::CallPropLex(k, n) => self.call_property(*k, *n, true, true)?,
            Op::CallSuper(k, n) => self.call_super(*k, *n, true)?,
            Op::CallSuperVoid(k, n) => self.call_super(*k, *n, false)?,
            Op::Call(n) => {
                let at = self.need(*n as usize + 2)?;
                self.settle_from(at);
                self.st.stack.truncate(at);
                let s = self.top();
                self.put(Instr::Call { s, n: *n as u16 });
                self.push(own(Ty::Any))?;
            }
            Op::CallMethod(d, n) => {
                let at = self.need(*n as usize + 1)?;
                self.settle_from(at);
                self.st.stack.truncate(at);
                let s = self.top();
                self.put(Instr::CallVirt { s, n: *n as u16, disp: *d });
                self.push(own(Ty::Any))?;
            }
            Op::CallStatic(m, n) => {
                let at = self.need(*n as usize + 1)?;
                self.settle_from(at);
                self.st.stack.truncate(at);
                let s = self.top();
                if self.emit {
                    let Some(def) = self.owner else {
                        return Err(Bad(1042, "Not an ABC method.".into()));
                    };
                    self.fns.push(VtEntry {
                        func: crate::Func::Abc(self.abc.method_id(*m)),
                        def,
                        ret: crate::object::TyRef::Known(Ty::Any),
                        name: crate::names::Atom(0),
                        fixed: true,
                    });
                    self.put(Instr::CallFn { s, n: *n as u16, f: self.fns.len() as u32 - 1 });
                }
                self.push(own(Ty::Any))?;
            }
            Op::Construct(n) => {
                let at = self.need(*n as usize + 1)?;
                let t = match self.st.stack[at].ty {
                    Ty::Class(m) => self.avm.class(m).meta_of.map(|c| self.avm.class_ty(c)),
                    _ => None,
                };
                let t = t.map_or(Ty::Any, |t| norm(self.avm, t));
                self.settle_from(at);
                self.st.stack.truncate(at);
                let s = self.top();
                self.put(Instr::Construct { s, n: *n as u16 });
                self.push(own(t))?;
            }
            Op::ConstructProp(k, n) => self.construct_prop(*k, *n)?,
            Op::ConstructSuper(n) => {
                let at = self.need(*n as usize + 1)?;
                self.settle_from(at);
                self.st.stack.truncate(at);
                let s = self.top();
                if let Some(b) = self.base() {
                    if b != self.avm.known.object {
                        self.put(Instr::ConstructSuper { s, n: *n as u16, class: b.0 });
                    }
                }
            }
            Op::ApplyType(n) => {
                let at = self.need(*n as usize + 1)?;
                let t = match (self.st.stack[at].ty, self.st.stack.get(at + 1).map(|e| e.ty)) {
                    (Ty::Class(m), Some(p)) if self.avm.class(m).meta_of == Some(self.avm.known.vector) => {
                        let e = match p {
                            Ty::Class(x) => self.avm.class(x).meta_of.map(|c| self.avm.class_ty(c)),
                            Ty::Null => Some(Ty::Any),
                            _ => None,
                        };
                        e.map(|e| {
                            let c = self.avm.vector_class(e);
                            Ty::Class(self.avm.class(c).meta)
                        })
                    }
                    _ => None,
                };
                self.settle_from(at);
                self.st.stack.truncate(at);
                let s = self.top();
                self.put(Instr::ApplyType { s, n: *n as u16 });
                self.push(own(t.unwrap_or(Ty::Any)))?;
            }
            Op::NewObject(n) => {
                let at = self.need(*n as usize * 2)?;
                self.settle_from(at);
                self.st.stack.truncate(at);
                let s = self.top();
                self.put(Instr::NewObject { s, n: *n as u16 });
                self.push(own(Ty::Any))?;
            }
            Op::NewArray(n) => {
                let at = self.need(*n as usize)?;
                self.settle_from(at);
                self.st.stack.truncate(at);
                let s = self.top();
                self.put(Instr::NewArray { s, n: *n as u16 });
                let t = Ty::Class(self.avm.known.array);
                self.push(own(t))?;
            }
            Op::NewClass(k) => {
                self.pop()?;
                self.needs_scopes = true;
                let d = self.top();
                self.put(Instr::NewClass { d, n: self.st.scopes.len() as R, class: *k });
                let abc = Rc::clone(&self.abc);
                let t = self.avm.link_class(&abc, *k).map_or(Ty::Any, |c| Ty::Class(self.avm.class(c).meta));
                self.push(own(t))?;
            }
            Op::NewFunction(k) => {
                let d = self.top();
                self.put(Instr::NewFunction { d, n: self.st.scopes.len() as R, method: self.abc.method_id(*k).0 });
                let t = Ty::Class(self.avm.known.function);
                self.push(own(t))?;
            }
            // Iteration
            Op::HasNext2(o, x) => {
                let n = self.locals as u32;
                if *o >= n || *x >= n {
                    return Err(Bad(1025, "An invalid register was accessed.".into()));
                }
                self.free_local(*o as R);
                self.free_local(*x as R);
                let d = self.top();
                self.put(Instr::HasNext2 { d, obj: *o as R, idx: *x as R });
                self.st.locals[*x as usize] = Ty::Int;
                self.push(own(Ty::Boolean))?;
            }
            Op::HasNext => self.binary(Instr::HasNext, Ty::Int)?,
            Op::NextName => self.binary(Instr::NextName, Ty::Any)?,
            Op::NextValue => {
                let k = self.need(2)?;
                let t = self.elem_ty(self.st.stack[k].ty).unwrap_or(Ty::Any);
                self.binary(Instr::NextValue, t)?;
            }
            // Domain memory
            Op::Li8 => self.mem_load(MemKind::I8)?,
            Op::Li16 => self.mem_load(MemKind::I16)?,
            Op::Li32 => self.mem_load(MemKind::I32)?,
            Op::Lf32 => self.mem_load(MemKind::F32)?,
            Op::Lf64 => self.mem_load(MemKind::F64)?,
            Op::Si8 => self.mem_store(MemKind::I8)?,
            Op::Si16 => self.mem_store(MemKind::I16)?,
            Op::Si32 => self.mem_store(MemKind::I32)?,
            Op::Sf32 => self.mem_store(MemKind::F32)?,
            Op::Sf64 => self.mem_store(MemKind::F64)?,
            Op::Sxi1 => self.unary(|d, a| Instr::SignExt(1, d, a), Ty::Int)?,
            Op::Sxi8 => self.unary(|d, a| Instr::SignExt(8, d, a), Ty::Int)?,
            Op::Sxi16 => self.unary(|d, a| Instr::SignExt(16, d, a), Ty::Int)?,
        }
        Ok(true)
    }
}

/// Every AVM2 opcode mnemonic lowered by `Lower::step` (exhaustive match over
/// `flint_swf::Op`).
pub const SUPPORTED_OPS: &[&str] = flint_swf::ALL_OP_NAMES;

/// How many stack entries a multiname's run-time parts take.
pub(crate) fn runtime_parts(m: &Mn) -> usize {
    (m.name == MnName::Runtime) as usize + (m.ns == MnNs::Runtime) as usize
}

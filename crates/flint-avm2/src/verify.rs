//! The verifier: finds a method's reachable code and its basic blocks,
//! then runs it abstractly, with types for values, until the state at every
//! block's start is settled. `lower.rs` holds the per-instruction step,
//! which both this pass and code emission share.

use std::rc::Rc;

use flint_swf::abc::{MethodBody, Op, decode_op_at};

use crate::Avm2;
use crate::ir::{Code, Handler, HandlerTy, Instr, IrCounts, Param};
use crate::link::Abc;
use crate::names::FxMap;
use crate::object::{ClassId, MethodId, Scope, Ty, VtEntry};
use crate::value::Value;

/// A verify error: Flash's error number and text.
pub struct Bad(pub i32, pub String);
pub type V<T> = Result<T, Bad>;

/// Where a stack entry's value is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Loc {
    /// In its own register.
    Own,
    /// Still in another register (a local or scope).
    Reg(u16),
    Int(i32),
    Const(u32),
    True,
    False,
    Null,
    Undef,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct E {
    pub ty: Ty,
    pub loc: Loc,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScopeEntry {
    pub ty: Ty,
    pub with: bool,
    /// It is local 0, which the method never changes.
    pub this: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct State {
    pub locals: Vec<Ty>,
    pub stack: Vec<E>,
    pub scopes: Vec<ScopeEntry>,
}

/// Code positions to op numbers.
#[derive(Default)]
pub(crate) struct Positions(Vec<u32>);

impl Positions {
    fn new(len: usize, ops: &[(u32, Op, u32)]) -> Positions {
        let mut at = vec![u32::MAX; len];
        for (i, o) in ops.iter().enumerate() {
            at[o.0 as usize] = i as u32;
        }
        Positions(at)
    }

    pub fn get(&self, pos: u32) -> Option<usize> {
        self.0.get(pos as usize).filter(|i| **i != u32::MAX).map(|i| *i as usize)
    }
}

/// The state a block starts in; its stack is always in its own registers.
pub(crate) struct Entry {
    locals: Box<[Ty]>,
    stack: Box<[Ty]>,
    scopes: Box<[ScopeEntry]>,
}

impl Entry {
    fn new(st: &State) -> Box<Entry> {
        Box::new(Entry {
            locals: st.locals.as_slice().into(),
            stack: st.stack.iter().map(|e| e.ty).collect(),
            scopes: st.scopes.as_slice().into(),
        })
    }

    fn load(&self, st: &mut State) {
        st.locals.clear();
        st.locals.extend_from_slice(&self.locals);
        st.stack.clear();
        st.stack.extend(self.stack.iter().map(|&ty| E { ty, loc: Loc::Own }));
        st.scopes.clear();
        st.scopes.extend_from_slice(&self.scopes);
    }
}

/// An object of the captured scope chain.
pub(crate) struct Outer {
    pub class: ClassId,
    pub with: bool,
}

pub(crate) struct Compiler<'a> {
    pub avm: &'a mut Avm2,
    pub abc: Rc<Abc>,
    pub body: &'a MethodBody<'static>,
    pub owner: Option<ClassId>,
    /// The captured scopes, or `None` when they may differ per closure.
    pub outer: Option<Vec<Outer>>,
    pub ops: Vec<(u32, Op, u32)>,
    /// The op at each code position.
    pub at: Positions,
    pub leader: Vec<bool>,
    pub entry: Vec<Option<Box<Entry>>>,
    pub work: Vec<usize>,
    pub st: State,
    pub emit: bool,
    pub locals: usize,
    pub max_scope: usize,
    pub max_stack: usize,
    pub this_fixed: bool,
    // Emission.
    pub code: Vec<Instr>,
    pub block: usize,
    pub consts: Vec<Value>,
    pub types: Vec<Ty>,
    pub mns: Vec<Rc<crate::names::Mn>>,
    pub mn_map: FxMap<u32, u32>,
    pub ics: Vec<crate::ir::Ic>,
    pub defs: Vec<crate::ir::DefRef>,
    pub fns: Vec<VtEntry>,
    pub switches: Vec<crate::ir::SwitchTable>,
    pub activation: Option<ClassId>,
    pub catches: FxMap<u32, ClassId>,
    pub ret: Ty,
    pub counts: IrCounts,
    pub needs_scopes: bool,
    pub scope_read: bool,
    /// `Move`s into scope registers, and whether each is just `this`.
    pub scope_moves: Vec<(usize, bool)>,
    /// The last instruction added two ints.
    pub int_result: bool,
    /// Locals that are written (or initialized by parameters) anywhere in reachable code.
    /// Locals with `false` are always `Undefined` at every reachable instruction.
    pub written_locals: Vec<bool>,
    pub is_ctor: bool,
}

pub(crate) fn jump(next: u32, off: i32) -> u32 {
    (next as i64 + off as i64) as u32
}

impl Avm2 {
    fn join_ty(&self, a: Ty, b: Ty) -> Ty {
        use Ty::*;
        if a == b {
            return a;
        }
        match (a, b) {
            (Int | Uint | Number, Int | Uint | Number) => Number,
            (Null, x @ (String | Class(_))) | (x @ (String | Class(_)), Null) => x,
            (Class(x), Class(y)) => {
                if self.is_subclass(x, y) {
                    return b;
                }
                if self.is_subclass(y, x) {
                    return a;
                }
                let (p, q) = (&self.class(x).supers, &self.class(y).supers);
                match p.iter().zip(q).take_while(|(a, b)| a == b).last() {
                    Some((c, _)) if *c != self.known.object => Class(*c),
                    _ => Any,
                }
            }
            _ => Any,
        }
    }
}

impl Compiler<'_> {
    fn target(&self, pos: u32) -> V<usize> {
        self.at.get(pos).ok_or_else(|| {
            Bad(1021, "At least one branch target was not on a valid instruction in the method.".into())
        })
    }

    /// Decodes everything control can reach.
    fn decode(&mut self) -> V<()> {
        let code = self.body.code;
        let mut list: Vec<(u32, Op, u32)> = Vec::new();
        let mut seen = vec![false; code.len()];
        let mut leaders: Vec<u32> = vec![0];
        let mut work: Vec<u32> = vec![0];
        for x in &self.body.exceptions {
            work.push(x.target);
            leaders.extend([x.target, x.from, x.to]);
        }
        while let Some(mut pos) = work.pop() {
            loop {
                match seen.get_mut(pos as usize) {
                    None => return Err(Bad(1020, "Code cannot fall off the end of a method.".into())),
                    Some(true) => break,
                    Some(s) => *s = true,
                }
                let (op, next) = decode_op_at(code, pos as usize)
                    .map_err(|_| Bad(1011, format!("Method contained illegal opcode {} at offset {pos}.", code[pos as usize])))?;
                let next = next as u32;
                let mut ends = false;
                match &op {
                    Op::Jump(o) => {
                        work.push(jump(next, *o));
                        leaders.push(jump(next, *o));
                        ends = true;
                    }
                    Op::IfNLt(o) | Op::IfNLe(o) | Op::IfNGt(o) | Op::IfNGe(o) | Op::IfTrue(o) | Op::IfFalse(o)
                    | Op::IfEq(o) | Op::IfNe(o) | Op::IfLt(o) | Op::IfLe(o) | Op::IfGt(o) | Op::IfGe(o)
                    | Op::IfStrictEq(o) | Op::IfStrictNe(o) => {
                        work.push(jump(next, *o));
                        leaders.extend([jump(next, *o), next]);
                    }
                    Op::LookupSwitch { default, cases } => {
                        for o in cases.iter().chain([default]) {
                            work.push(jump(pos, *o));
                            leaders.push(jump(pos, *o));
                        }
                        ends = true;
                    }
                    Op::ReturnValue | Op::ReturnVoid | Op::Throw => ends = true,
                    _ => {}
                }
                list.push((pos, op, next));
                if ends {
                    break;
                }
                pos = next;
            }
        }
        list.sort_by_key(|o| o.0);
        self.at = Positions::new(code.len(), &list);
        self.leader = vec![false; list.len()];
        for l in leaders {
            // A try range may start or end in code that is never reached.
            if let Some(i) = self.at.get(l) {
                self.leader[i] = true;
            }
        }
        // Where the next op in order is not the one control falls into.
        for i in 0..list.len() {
            let ends = matches!(list[i].1, Op::Jump(_) | Op::LookupSwitch { .. } | Op::ReturnValue | Op::ReturnVoid | Op::Throw);
            if !ends {
                let n = self.target_in(&list, list[i].2)?;
                if n != i + 1 {
                    self.leader[n] = true;
                }
            }
        }
        self.ops = list;
        Ok(())
    }

    fn target_in(&self, _l: &[(u32, Op, u32)], pos: u32) -> V<usize> {
        self.target(pos)
    }

    /// Merges the current state into a block's entry state.
    pub fn flow(&mut self, t: usize, st: &State) -> V<()> {
        match self.entry[t].as_mut() {
            None => {
                self.entry[t] = Some(Entry::new(st));
                self.work.push(t);
            }
            Some(old) => {
                if old.stack.len() != st.stack.len() {
                    return Err(Bad(1030, format!("Stack depth is unbalanced. {} != {}.", old.stack.len(), st.stack.len())));
                }
                if old.scopes.len() != st.scopes.len() {
                    return Err(Bad(1031, format!("Scope depth is unbalanced. {} != {}.", old.scopes.len(), st.scopes.len())));
                }
                let mut changed = false;
                let types = old.locals.iter_mut().zip(&st.locals);
                for (a, b) in types.chain(old.stack.iter_mut().zip(st.stack.iter().map(|e| &e.ty))) {
                    if *a != *b {
                        let j = self.avm.join_ty(*a, *b);
                        changed |= j != *a;
                        *a = j;
                    }
                }
                for (a, b) in old.scopes.iter_mut().zip(&st.scopes) {
                    let j = ScopeEntry { ty: self.avm.join_ty(a.ty, b.ty), with: a.with | b.with, this: a.this & b.this };
                    changed |= j != *a;
                    *a = j;
                }
                if changed {
                    self.work.push(t);
                }
            }
        }
        Ok(())
    }

    /// Types flowing into the handlers covering an op.
    fn flow_handlers(&mut self, i: usize) -> V<()> {
        let pos = self.ops[i].0;
        let body = self.body;
        for x in &body.exceptions {
            if pos >= x.from && pos < x.to {
                let t = self.target(x.target)?;
                let ty = if x.exc_type == 0 {
                    Ty::Any
                } else {
                    let abc = Rc::clone(&self.abc);
                    self.avm.type_of_mn(&abc, x.exc_type).unwrap_or(Ty::Any)
                };
                let st = State {
                    locals: self.st.locals.clone(),
                    stack: vec![E { ty, loc: Loc::Own }],
                    scopes: Vec::new(),
                };
                self.flow(t, &st)?;
            }
        }
        Ok(())
    }

    fn analyse(&mut self, start: State) -> V<()> {
        self.flow(0, &start)?;
        let mut rounds = 0usize;
        while let Some(b) = self.work.pop() {
            rounds += 1;
            if rounds > 200_000 {
                return Err(Bad(1030, "Stack depth is unbalanced.".into()));
            }
            let Some(e) = &self.entry[b] else {
                continue;
            };
            e.load(&mut self.st);
            self.flow_handlers(b)?;
            let mut i = b;
            loop {
                let op = self.ops[i].1.clone();
                let written = written_regs(&op);
                // Kill stores undefined, so it changes a local without counting as a write.
                let sets = written.iter().any(Option::is_some) || matches!(op, Op::Kill(_));
                for r in written.into_iter().flatten() {
                    if let Some(w) = self.written_locals.get_mut(r as usize) {
                        *w = true;
                    }
                }
                let goes = self.step(i, &op)?;
                if !goes {
                    break;
                }
                if sets {
                    self.flow_handlers(i)?;
                }
                let n = self.target(self.ops[i].2)?;
                if self.leader[n] {
                    let st = std::mem::take(&mut self.st);
                    self.flow(n, &st)?;
                    break;
                }
                i = n;
            }
        }
        Ok(())
    }

    fn emit_all(&mut self) -> V<(Vec<u32>, Vec<u32>)> {
        self.emit = true;
        let n = self.ops.len();
        // Where each op's code starts, and each block's.
        let mut starts = vec![0u32; n + 1];
        let mut alive = false;
        for i in 0..n {
            if self.leader[i] {
                if alive {
                    self.flush();
                }
                alive = self.entry[i].is_some();
                self.block = self.code.len();
                self.int_result = false;
                if let Some(e) = self.entry[i].take() {
                    e.load(&mut self.st);
                }
            }
            starts[i] = self.code.len() as u32;
            if !alive {
                continue;
            }
            let op = self.ops[i].1.clone();
            let before = self.code.len();
            alive = self.step(i, &op)?;
            if self.code.len() == before && !matches!(op, Op::Pop) {
                // Nothing emitted: the previous instruction still counts
                // as the last one.
            }
            if alive {
                let t = self.target(self.ops[i].2)?;
                if t != i + 1 {
                    self.flush();
                    self.code.push(Instr::Jump(t as u32));
                    alive = false;
                }
            }
        }
        starts[n] = self.code.len() as u32;
        Ok((starts.clone(), starts))
    }
}

/// Retargets every branch of an instruction.
fn retarget(i: &mut Instr, f: &dyn Fn(u32) -> u32) {
    use Instr::*;
    match i {
        Jump(t) | Loop(t) => *t = f(*t),
        BrTrue(_, t) | BrFalse(_, t) => *t = f(*t),
        BrLtI(_, _, t) | BrLeI(_, _, t) | BrGtI(_, _, t) | BrGeI(_, _, t) | BrEqI(_, _, t) | BrNeI(_, _, t)
        | BrLt(_, _, t) | BrLe(_, _, t) | BrGt(_, _, t) | BrGe(_, _, t) | BrNotLt(_, _, t) | BrNotLe(_, _, t)
        | BrNotGt(_, _, t) | BrNotGe(_, _, t) | BrEq(_, _, t) | BrNe(_, _, t) | BrSEq(_, _, t) | BrSNe(_, _, t) => {
            *t = f(*t)
        }
        _ => {}
    }
}

/// Verifies and compiles a method for closures over `scope`. `loose` makes
/// no assumption about what the captured scopes are.
pub fn compile(avm: &mut Avm2, m: MethodId, scope: &Scope, loose: bool) -> Result<Code, (i32, String)> {
    compile_method(avm, m, scope, loose).map_err(|b| (b.0, b.1))
}

fn compile_method(avm: &mut Avm2, m: MethodId, scope: &Scope, loose: bool) -> V<Code> {
    let (abc, idx, body, owner) = {
        let x = &avm.methods[m.0 as usize];
        (Rc::clone(&x.abc), x.idx, x.body, x.owner)
    };
    let keep = Rc::clone(&abc);
    let info = &keep.file.methods[idx as usize];
    let Some(body) = body.and_then(|b| keep.file.bodies.get(b as usize)) else {
        return Err(Bad(1042, "Not an ABC method.".into()));
    };
    let outer: Vec<Outer> = scope.objs.iter().map(|(v, w)| Outer { class: avm.class_of(v), with: *w }).collect();
    let outer_ids: Vec<ClassId> = outer.iter().map(|o| o.class).collect();

    let mut params = Vec::new();
    let mut locals: Vec<Ty> = Vec::new();
    // A method's `this` is its class; a closure's can be anything.
    let this_ty = match owner {
        Some(c) => Ty::Class(c),
        None => Ty::Any,
    };
    locals.push(this_ty);
    for p in &info.params {
        match avm.type_of_mn(&abc, *p) {
            Some(t) => {
                params.push(Param::Known(t));
                locals.push(norm(avm, t));
            }
            None => {
                params.push(Param::Late(*p));
                locals.push(Ty::Any);
            }
        }
    }
    let mut optional = Vec::new();
    for (i, k) in &info.options {
        optional.push(avm.const_value(&abc, *i, *k));
    }
    let array = avm.known.array;
    let (rest, arguments) = (info.flags & 4 != 0, info.flags & 1 != 0);
    if rest || arguments {
        locals.push(Ty::Class(array));
    }
    let first_uninit = locals.len();
    let n = (body.locals as usize).max(locals.len());
    locals.resize(n, Ty::Void);
    let mut written_locals = vec![false; n];
    for w in &mut written_locals[..first_uninit] {
        *w = true;
    }
    let ret = avm.type_of_mn(&abc, info.return_type);
    let is_ctor = owner.is_some_and(|c| {
        avm.class(c).ctor.as_ref().is_some_and(|e| matches!(e.func, crate::Func::Abc(x) if x == m) && e.def == c)
    });

    let max_scope = body.max_scope.saturating_sub(body.init_scope) as usize + 1;
    let max_stack = body.max_stack as usize + 2;
    if n + max_scope + max_stack > 60_000 {
        return Err(Bad(1025, "An invalid register was accessed.".into()));
    }
    let mut c = Compiler {
        avm,
        abc: Rc::clone(&abc),
        body,
        owner,
        outer: (!loose).then_some(outer),
        ops: Vec::new(),
        at: Positions::default(),
        leader: Vec::new(),
        entry: Vec::new(),
        work: Vec::new(),
        st: State::default(),
        emit: false,
        locals: n,
        max_scope,
        max_stack,
        this_fixed: true,
        code: Vec::new(),
        block: 0,
        consts: Vec::new(),
        types: Vec::new(),
        mns: Vec::new(),
        mn_map: FxMap::default(),
        ics: Vec::new(),
        defs: Vec::new(),
        fns: Vec::new(),
        switches: Vec::new(),
        activation: None,
        catches: FxMap::default(),
        ret: ret.unwrap_or(Ty::Any),
        counts: IrCounts::default(),
        needs_scopes: false,
        scope_read: false,
        scope_moves: Vec::new(),
        int_result: false,
        written_locals,
        is_ctor,
    };
    c.decode()?;
    c.entry.resize_with(c.ops.len(), || None);
    c.this_fixed = !c.ops.iter().any(|o| {
        matches!(o.1, Op::SetLocal(0) | Op::SetLocal0 | Op::Kill(0) | Op::IncLocal(0) | Op::DecLocal(0) | Op::IncLocalI(0) | Op::DecLocalI(0))
            || matches!(o.1, Op::HasNext2(a, b) if a == 0 || b == 0)
    });
    if !body.traits.is_empty() || info.flags & 2 != 0 {
        let a = c.avm.scope_class(&abc, &body.traits, "activation");
        c.activation = Some(a);
    }
    c.analyse(State { locals, ..State::default() })?;
    let (starts, _) = c.emit_all()?;

    // Drop the scope moves nothing reads, and renumber.
    let mut dead = vec![false; c.code.len() + 1];
    let needs_scopes = c.needs_scopes || c.code.iter().any(|i| matches!(i, Instr::NewFunction { .. }));
    if !needs_scopes {
        for (i, this) in &c.scope_moves {
            if *this || !c.scope_read {
                dead[*i] = true;
            }
        }
    }
    for (i, x) in c.code.iter().enumerate() {
        if matches!(x, Instr::Nop) {
            dead[i] = true;
        }
    }
    let mut map = vec![0u32; c.code.len() + 1];
    let mut k = 0;
    for i in 0..c.code.len() {
        map[i] = k;
        k += !dead[i] as u32;
    }
    map[c.code.len()] = k;
    let to_new = |op: u32| map[starts[op as usize] as usize];
    let mut instrs: Vec<Instr> = Vec::with_capacity(k as usize);
    for (i, x) in c.code.iter().enumerate() {
        if !dead[i] {
            let mut x = *x;
            retarget(&mut x, &to_new);
            if let Instr::Jump(t) = x {
                if t <= instrs.len() as u32 {
                    x = Instr::Loop(t);
                }
            }
            instrs.push(x);
        }
    }
    // Backward conditional branches also have to notice the deadline: they
    // count through `Loop`, so each gets one to go through.
    let mut i = 0;
    let end = instrs.len();
    while i < end {
        let here = i as u32;
        let mut x = instrs[i];
        let mut back = None;
        retarget(&mut x, &|t| if t <= here { u32::MAX } else { t });
        let probe = std::cell::Cell::new(None);
        let mut y = instrs[i];
        retarget(&mut y, &|t| {
            if t <= here {
                probe.set(Some(t));
            }
            t
        });
        if !matches!(instrs[i], Instr::Loop(_)) {
            back = probe.get();
        }
        if let Some(t) = back {
            let at = instrs.len() as u32;
            retarget(&mut instrs[i], &|_| at);
            instrs.push(Instr::Loop(t));
        }
        i += 1;
    }
    for s in &mut c.switches {
        s.default = to_new(s.default);
        for x in &mut s.cases {
            *x = to_new(*x);
        }
    }
    let first_at = |pos: u32| -> u32 {
        let i = c.ops.partition_point(|o| o.0 < pos);
        to_new(i as u32)
    };
    let stack0 = (c.locals + c.max_scope) as u16;
    let mut handlers = Vec::new();
    for x in &body.exceptions {
        let Some(t) = c.at.get(x.target) else {
            continue;
        };
        let ty = if x.exc_type == 0 {
            HandlerTy::Any
        } else {
            match c.avm.type_of_mn(&abc, x.exc_type) {
                Some(Ty::Any) => HandlerTy::Any,
                Some(t) => HandlerTy::Known(t),
                None => HandlerTy::Never,
            }
        };
        handlers.push(Handler { from: first_at(x.from), to: first_at(x.to), target: to_new(t as u32), ty, reg: stack0 });
    }
    let regs = (c.locals + c.max_scope + c.max_stack + 2) as u32;
    c.counts.instrs = instrs.len() as u32;
    Ok(Code {
        instrs,
        regs,
        locals: c.locals as u32,
        params,
        optional,
        rest,
        arguments,
        ret: match ret {
            Some(t) => Param::Known(t),
            None => Param::Late(info.return_type),
        },
        handlers,
        consts: c.consts,
        types: c.types,
        mns: c.mns,
        ics: c.ics.into(),
        defs: c.defs.into(),
        fns: c.fns,
        switches: c.switches,
        method: m,
        activation: c.activation,
        outer: outer_ids,
        counts: c.counts,
    })
}

/// A declared type as the verifier tracks it: an `Object` can hold any
/// primitive, so it says nothing.
pub(crate) fn norm(avm: &Avm2, t: Ty) -> Ty {
    match t {
        Ty::Class(c) if c == avm.known.object => Ty::Any,
        t => t,
    }
}

/// The local registers `op` stores a value into.
fn written_regs(op: &Op) -> [Option<u32>; 2] {
    match *op {
        Op::SetLocal(r) | Op::IncLocal(r) | Op::DecLocal(r) | Op::IncLocalI(r) | Op::DecLocalI(r) => [Some(r), None],
        Op::SetLocal0 => [Some(0), None],
        Op::SetLocal1 => [Some(1), None],
        Op::SetLocal2 => [Some(2), None],
        Op::SetLocal3 => [Some(3), None],
        Op::HasNext2(o, x) => [Some(o), Some(x)],
        _ => [None, None],
    }
}

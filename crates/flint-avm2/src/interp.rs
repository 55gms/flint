//! The interpreter. Calls between AS3 functions push a frame and stay in
//! the same loop; natives that call back start a nested one.

use std::rc::Rc;

use flint_heap::ObjRef;

use crate::builtins::xml;
use crate::ir::{Cmp, Code, HandlerTy, Hit, IC_WAYS, Ic, Instr, MemKind, Param, R};
use crate::link::RunState;
use crate::names::{Mn, MnName, MnNs};
use crate::object::{ClassId, Func, Key, MethodId, NativeData, Prop, Scope, Ty};
use crate::props::{PKey, Pn};
use crate::value::{Value, to_i32, to_u32};
use crate::{Avm2, Avm2Error, Cx, Res, STACK};

pub(crate) struct Frame {
    code: *const Code,
    pc: usize,
    /// The receiver's register, local 0.
    base: usize,
    /// Where the result goes.
    dst: usize,
    pub scope: Rc<Scope>,
    /// The object a constructor is making: the call's result.
    pub made: Option<ObjRef>,
    pub method: MethodId,
}

/// Registers one past the last the frame uses.
fn top_of(f: &Frame) -> usize {
    // SAFETY: a frame's code is kept by its method, which is never freed.
    f.base + unsafe { (*f.code).regs } as usize
}

const MAX_NESTING: u32 = 160;

impl Cx<'_> {
    /// Calls a function with the given captured scopes.
    pub fn invoke(&mut self, func: Func, scope: &Rc<Scope>, this: &Value, args: &[Value]) -> Res<Value> {
        let m = match func {
            Func::Native(f) => return f(self, this, args),
            Func::Abc(m) => m,
        };
        if self.avm.nesting >= MAX_NESTING || self.avm.sp + args.len() + 8 > STACK {
            return Err(self.error("StackOverflowError", 1023, "Stack overflow occurred."));
        }
        let base = self.avm.sp;
        self.avm.stack[base] = this.clone();
        for (i, a) in args.iter().enumerate() {
            self.avm.stack[base + 1 + i] = a.clone();
        }
        let floor = self.avm.frames.len();
        self.enter(m, Rc::clone(scope), base, args.len(), base, None)?;
        self.avm.nesting += 1;
        let r = self.run(floor);
        self.avm.nesting -= 1;
        self.avm.sp = base;
        r
    }

    /// The compiled code of a method, compiling it on its first call.
    fn code(&mut self, m: MethodId, scope: &Scope) -> Res<*const Code> {
        let x = &self.avm.methods[m.0 as usize];
        if let Some(c) = &x.code {
            if x.owner.is_some() || same_scopes(self.avm, c, scope) {
                return Ok(Rc::as_ptr(c));
            }
            if let Some(l) = &x.loose {
                return Ok(Rc::as_ptr(l));
            }
        }
        if let Some(b) = &x.bad {
            let b = Rc::clone(b);
            return Err(self.error("VerifyError", 0, &b));
        }
        let loose = x.code.is_some();
        match crate::verify::compile(self.avm, m, scope, loose) {
            Ok(c) => {
                let c = Rc::new(c);
                let p = Rc::as_ptr(&c);
                let x = &mut self.avm.methods[m.0 as usize];
                if loose {
                    x.loose = Some(c);
                } else {
                    x.code = Some(c);
                }
                Ok(p)
            }
            Err((id, msg)) => {
                let text = format!("Error #{id}: {msg}");
                let n = self.avm.method_name(m);
                self.host.trace(&format!("VerifyError in {n}: {text}"));
                self.avm.methods[m.0 as usize].bad = Some(text.as_str().into());
                Err(self.error("VerifyError", 0, &text))
            }
        }
    }

    /// Pushes a frame whose receiver and arguments are already in place.
    fn enter(
        &mut self,
        m: MethodId,
        scope: Rc<Scope>,
        base: usize,
        argc: usize,
        dst: usize,
        made: Option<ObjRef>,
    ) -> Res<()> {
        let code = self.code(m, &scope)?;
        // SAFETY: the method keeps its code for good.
        let c = unsafe { &*code };
        if base + c.regs as usize + 64 > STACK || self.avm.frames.len() as u32 >= self.avm.max_depth {
            return Err(self.error("StackOverflowError", 1023, "Stack overflow occurred."));
        }
        let np = c.params.len();
        let sp = base + (c.regs as usize).max(argc + 1);
        if argc < np - c.optional.len().min(np) || (argc > np && !c.rest && !c.arguments) {
            let n = self.avm.method_name(m);
            let want = np - c.optional.len().min(np);
            return Err(self.arg_error(1063, &format!("Argument count mismatch on {n}(). Expected {want}, got {argc}.")));
        }
        self.avm.sp = sp;
        if c.rest || c.arguments {
            let from = if c.arguments { 0 } else { np };
            let v: Vec<Value> = if from < argc { self.avm.stack[base + 1 + from..base + 1 + argc].to_vec() } else { Vec::new() };
            let a = self.avm.new_array(v);
            if c.arguments {
                // `arguments.callee`: only reachable for closures.
                let f = self.avm.new_function(Func::Abc(m), Rc::clone(&scope), None, None, self.avm.methods[m.0 as usize].name);
                if let Value::Obj(o) = &a {
                    let k = Key::atom(self.avm.atoms.callee);
                    self.avm.heap.get_mut(*o).dynamic_mut().insert(k, Value::Obj(f), None, true);
                }
            }
            self.avm.stack[base + 1 + np] = a;
        }
        for i in 0..np {
            if i >= argc {
                self.avm.stack[base + 1 + i] = c.optional[i + c.optional.len() - np].clone();
            }
            match c.params[i] {
                Param::Known(Ty::Any) => {}
                Param::Known(t) => {
                    let v = &self.avm.stack[base + 1 + i];
                    if !fits_fast(self.avm, v, t) {
                        let v = std::mem::take(&mut self.avm.stack[base + 1 + i]);
                        self.avm.stack[base + 1 + i] = self.coerce(v, t)?;
                    }
                }
                Param::Late(mn) => {
                    let abc = Rc::clone(&self.avm.methods[m.0 as usize].abc);
                    if let Some(t) = self.avm.type_of_mn(&abc, mn) {
                        let v = std::mem::take(&mut self.avm.stack[base + 1 + i]);
                        self.avm.stack[base + 1 + i] = self.coerce(v, t)?;
                    }
                }
            }
        }
        let first = 1 + np + (c.rest || c.arguments) as usize;
        for r in first..c.locals as usize {
            self.avm.stack[base + r] = Value::Undefined;
        }
        if self.avm.profiling {
            self.profile_boundary();
            let p = &self.avm.methods[m.0 as usize].prof;
            let (t, n) = p.get();
            p.set((t, n.saturating_add(1)));
        }
        self.avm.frames.push(Frame { code, pc: 0, base, dst, scope, made, method: m });
        Ok(())
    }

    /// Runs until the frame above `floor` returns.
    fn run(&mut self, floor: usize) -> Res<Value> {
        loop {
            let e = match self.exec(floor) {
                Ok(v) => return Ok(v),
                Err(e) => e,
            };
            // Find a handler, dropping frames that have none.
            loop {
                if self.avm.frames.len() <= floor {
                    return Err(e);
                }
                let Some(f) = self.avm.frames.last() else {
                    return Err(e);
                };
                // SAFETY: as in `code`.
                let c = unsafe { &*f.code };
                let pc = f.pc as u32;
                let mut hit = None;
                if let Avm2Error::Thrown(v) = &e {
                    for h in &c.handlers {
                        if pc >= h.from && pc < h.to {
                            let ok = match h.ty {
                                HandlerTy::Any => true,
                                HandlerTy::Known(t) => self.avm.is_type(v, t),
                                HandlerTy::Never => false,
                            };
                            if ok {
                                hit = Some((h.target, h.reg, v.clone()));
                                break;
                            }
                        }
                    }
                }
                if let Some((t, r, v)) = hit {
                    let top = top_of(f);
                    let base = f.base;
                    self.avm.stack[base + r as usize] = v;
                    if let Some(f) = self.avm.frames.last_mut() {
                        f.pc = t as usize;
                    }
                    self.avm.sp = top;
                    break;
                }
                self.leave();
                if self.avm.frames.len() == floor {
                    return Err(e);
                }
            }
        }
    }

    #[inline]
    fn leave(&mut self) -> Option<Frame> {
        if self.avm.profiling {
            self.profile_boundary();
        }
        self.avm.frames.pop()
    }

    /// Charge only the innermost ABC frame since the last push or pop.
    /// A new outer invocation resets the clock, excluding idle time.
    #[cold]
    fn profile_boundary(&mut self) {
        let now = self.host.wall_ms();
        if let Some(f) = self.avm.frames.last() {
            let p = &self.avm.methods[f.method.0 as usize].prof;
            let (t, n) = p.get();
            p.set((t + (now - self.avm.prof_last).max(0.0), n));
        }
        self.avm.prof_last = now;
    }

    #[cold]
    fn tick(&mut self) -> Res<()> {
        self.avm.ticks = 0;
        let now = self.host.wall_ms();
        if now > self.avm.deadline {
            return Err(Avm2Error::Timeout);
        }
        // A script that makes millions of objects in one go cannot wait
        // for the frame to end. Everything it uses is in registers here.
        if self.avm.nesting == 1 && self.avm.heap.len() > 400_000 && self.avm.heap.should_collect() {
            let Cx { avm, host } = self;
            avm.collect(*host);
        }
        Ok(())
    }

    fn exec(&mut self, floor: usize) -> Res<Value> {
        let stack: *mut Value = self.avm.stack.as_mut_ptr();
        let (mut code, mut pc, mut base_i, mut base): (&Code, usize, usize, *mut Value);
        let mut method: MethodId;
        macro_rules! load_frame {
            () => {{
                let f = self.avm.frames.last().expect("a frame to run");
                // SAFETY: code lives as long as its method; the value
                // stack never moves and `enter` checked the frame fits.
                unsafe {
                    code = &*f.code;
                    base = stack.add(f.base);
                }
                pc = f.pc;
                base_i = f.base;
                method = f.method;
                self.avm.sp = f.base + code.regs as usize;
            }};
        }
        load_frame!();
        macro_rules! fail {
            ($e:expr) => {{
                let e = $e;
                if let Some(f) = self.avm.frames.last_mut() {
                    f.pc = pc;
                }
                return Err(e);
            }};
        }
        macro_rules! tri {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => fail!(e),
                }
            };
        }
        // Registers: the verifier keeps every index below the frame's size.
        macro_rules! r {
            ($i:expr) => {
                unsafe { &*base.add($i as usize) }
            };
        }
        macro_rules! w {
            ($i:expr, $v:expr) => {{
                let v: Value = $v;
                unsafe { *base.add($i as usize) = v };
            }};
        }
        macro_rules! args {
            ($s:expr, $n:expr) => {
                unsafe { std::slice::from_raw_parts(base.add($s as usize + 1), $n as usize) }
            };
        }
        macro_rules! tick {
            () => {
                self.avm.ticks += 1;
                if self.avm.ticks >= 1024 {
                    tri!(self.tick());
                }
            };
        }
        // Starts a call whose receiver is at absolute register $b.
        macro_rules! call {
            ($func:expr, $scope:expr, $b:expr, $n:expr, $dst:expr, $made:expr) => {{
                let b: usize = $b;
                let n = $n as usize;
                let dst: usize = $dst;
                match $func {
                    Func::Native(f) => {
                        let (this, a) = unsafe { (&*stack.add(b), std::slice::from_raw_parts(stack.add(b + 1), n)) };
                        let v = tri!(f(self, this, a));
                        let made: Option<ObjRef> = $made;
                        unsafe { *stack.add(dst) = made.map(Value::Obj).unwrap_or(v) };
                    }
                    Func::Abc(m) => {
                        tick!();
                        tri!(self.enter(m, $scope, b, n, dst, $made));
                        let k = self.avm.frames.len();
                        if k >= 2 {
                            self.avm.frames[k - 2].pc = pc + 1;
                        }
                        load_frame!();
                        continue;
                    }
                }
            }};
        }
        // Calls the function or class value $f: receiver at $b, $n
        // arguments after it.
        macro_rules! call_value {
            ($f:expr, $b:expr, $n:expr, $dst:expr, $name:expr) => {{
                let f: Value = $f;
                let b: usize = $b;
                let func = match &f {
                    Value::Obj(o) => match &self.avm.heap.get(*o).native {
                        NativeData::Func(d) => Some((d.func, Rc::clone(&d.scope), d.this.clone())),
                        _ => None,
                    },
                    _ => None,
                };
                match func {
                    Some((func, scope, bound)) => {
                        if let Some(t) = bound {
                            unsafe { *stack.add(b) = t };
                        } else if unsafe { (*stack.add(b)).is_nullish() } {
                            let g = scope.objs.first().map(|g| g.0.clone()).unwrap_or(Value::Null);
                            unsafe { *stack.add(b) = g };
                        }
                        call!(func, scope, b, $n, $dst, None);
                    }
                    None => {
                        if !self.is_callable(&f) {
                            let n: String = $name;
                            fail!(self.type_error(1006, &format!("{n} is not a function.")));
                        }
                        let (this, a) =
                            unsafe { (&*stack.add(b), std::slice::from_raw_parts(stack.add(b + 1), $n as usize)) };
                        let v = tri!(self.call_value(&f, this, a));
                        unsafe { *stack.add($dst) = v };
                    }
                }
            }};
        }
        macro_rules! scope_of {
            ($def:expr) => {
                Rc::clone(&self.avm.classes[$def.0 as usize].scope)
            };
        }
        // `new C(…)` with the class object at register $s and $n arguments.
        macro_rules! construct {
            ($f:expr, $s:expr, $n:expr) => {{
                let f: Value = $f;
                let class = match &f {
                    Value::Obj(o) => match &self.avm.heap.get(*o).native {
                        NativeData::Class(c) => Some(*c),
                        _ => None,
                    },
                    _ => None,
                };
                match class.filter(|c| self.avm.classes[c.0 as usize].construct.is_none()) {
                    Some(c) => {
                        let o = tri!(self.allocate(c));
                        let made = o.obj();
                        w!($s, o);
                        if let Some(e) = &self.avm.classes[c.0 as usize].ctor {
                            let (func, def) = (e.func, e.def);
                            let scope = scope_of!(def);
                            call!(func, scope, base_i + $s as usize, $n, base_i + $s as usize, made);
                        }
                    }
                    None => {
                        let v = tri!(self.construct(&f, args!($s, $n)));
                        w!($s, v);
                    }
                }
            }};
        }
        macro_rules! num2 {
            ($d:expr, $a:expr, $b:expr, $op:tt) => {{
                let (a, b) = (r!($a), r!($b));
                let v = match (a, b) {
                    (Value::Number(x), Value::Number(y)) => x $op y,
                    _ => match (a.num(), b.num()) {
                        (Some(x), Some(y)) => x $op y,
                        _ => {
                            let x = tri!(self.to_num(a));
                            let y = tri!(self.to_num(b));
                            x $op y
                        }
                    },
                };
                w!($d, Value::Number(v));
            }};
        }
        macro_rules! int2 {
            ($a:expr, $b:expr) => {{
                let (a, b) = (r!($a), r!($b));
                match (a, b) {
                    (Value::Int(x), Value::Int(y)) => (*x, *y),
                    _ => (tri!(self.to_int(a)), tri!(self.to_int(b))),
                }
            }};
        }
        macro_rules! int1 {
            ($a:expr) => {{
                let a = r!($a);
                match a {
                    Value::Int(x) => *x,
                    _ => tri!(self.to_int(a)),
                }
            }};
        }
        macro_rules! br_i {
            ($a:expr, $b:expr, $t:expr, $op:tt) => {{
                let (x, y) = match (r!($a), r!($b)) {
                    (Value::Int(x), Value::Int(y)) => (*x as f64, *y as f64),
                    (a, b) => (a.prim_number(), b.prim_number()),
                };
                if x $op y {
                    pc = $t as usize;
                    continue;
                }
            }};
        }
        macro_rules! br_c {
            ($a:expr, $b:expr, $t:expr, $c:expr, $op:tt, $neg:expr) => {{
                let (a, b) = (r!($a), r!($b));
                let hit = match (a, b) {
                    (Value::Number(x), Value::Number(y)) => (x $op y) != $neg,
                    (Value::Int(x), Value::Int(y)) => (x $op y) != $neg,
                    _ => tri!(self.compare($c, a, b)),
                };
                if hit {
                    pc = $t as usize;
                    continue;
                }
            }};
        }

        loop {
            let i = unsafe { *code.instrs.get_unchecked(pc) };
            match i {
                Instr::Nop => {}
                Instr::Move(d, a) => w!(d, r!(a).clone()),
                Instr::K(d, k) => w!(d, code.consts[k as usize].clone()),
                Instr::KInt(d, k) => w!(d, Value::Int(k)),
                Instr::KTrue(d) => w!(d, Value::Bool(true)),
                Instr::KFalse(d) => w!(d, Value::Bool(false)),
                Instr::KNull(d) => w!(d, Value::Null),
                Instr::KUndef(d) => w!(d, Value::Undefined),

                Instr::AddI(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    w!(d, Value::Int(x.wrapping_add(y)));
                }
                Instr::SubI(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    w!(d, Value::Int(x.wrapping_sub(y)));
                }
                Instr::MulI(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    let v = match x.checked_mul(y) {
                        Some(v) => v,
                        None => to_i32(x as f64 * y as f64),
                    };
                    w!(d, Value::Int(v));
                }
                Instr::AddIK(d, a, k) => {
                    let x = int1!(a);
                    w!(d, Value::Int(x.wrapping_add(k)));
                }
                Instr::AddN(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) = (r!(a), r!(b)) {
                        let v = match x.checked_add(*y) {
                            Some(v) => Value::Int(v),
                            None => Value::Number(*x as f64 + *y as f64),
                        };
                        w!(d, v);
                    } else {
                        num2!(d, a, b, +)
                    }
                }
                Instr::SubN(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) = (r!(a), r!(b)) {
                        let v = match x.checked_sub(*y) {
                            Some(v) => Value::Int(v),
                            None => Value::Number(*x as f64 - *y as f64),
                        };
                        w!(d, v);
                    } else {
                        num2!(d, a, b, -)
                    }
                }
                Instr::MulN(d, a, b) => num2!(d, a, b, *),
                Instr::DivN(d, a, b) => num2!(d, a, b, /),
                Instr::ModN(d, a, b) => {
                    let (a, b) = (r!(a), r!(b));
                    if let (Value::Int(x), Value::Int(y)) = (a, b) {
                        if *x >= 0 && *y > 0 {
                            w!(d, Value::Int(x % y));
                            pc += 1;
                            continue;
                        }
                    }
                    let (x, y) = (tri!(self.to_num(a)), tri!(self.to_num(b)));
                    w!(d, Value::Number(x % y));
                }
                Instr::AddNK(d, a, k) => {
                    let v = match r!(a) {
                        Value::Number(x) => Value::Number(x + k as f64),
                        Value::Int(x) => match x.checked_add(k) {
                            Some(v) => Value::Int(v),
                            None => Value::Number(*x as f64 + k as f64),
                        },
                        a => Value::Number(tri!(self.to_num(a)) + k as f64),
                    };
                    w!(d, v);
                }
                Instr::AddAny(d, a, b) => {
                    let (x, y) = (r!(a), r!(b));
                    let v = if d == a && matches!((x, y), (Value::Str(_), Value::Str(_))) {
                        // `s += t`: grow in place when nothing shares it.
                        let mut s = std::mem::take(unsafe { &mut *base.add(d as usize) });
                        if let (Value::Str(s), Value::Str(t)) = (&mut s, r!(b)) {
                            s.append(t);
                        }
                        s
                    } else {
                        tri!(self.add(x, y))
                    };
                    w!(d, v);
                }
                Instr::Neg(d, a) => {
                    let v = match r!(a) {
                        Value::Number(x) => Value::Number(-x),
                        Value::Int(x) if *x != 0 && *x != i32::MIN => Value::Int(-x),
                        a => Value::Number(-tri!(self.to_num(a))),
                    };
                    w!(d, v);
                }
                Instr::NegI(d, a) => {
                    let x = int1!(a);
                    w!(d, Value::Int(x.wrapping_neg()));
                }
                Instr::BitAnd(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    w!(d, Value::Int(x & y));
                }
                Instr::BitOr(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    w!(d, Value::Int(x | y));
                }
                Instr::BitXor(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    w!(d, Value::Int(x ^ y));
                }
                Instr::Shl(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    w!(d, Value::Int(x.wrapping_shl(y as u32)));
                }
                Instr::Shr(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    w!(d, Value::Int(x.wrapping_shr(y as u32)));
                }
                Instr::UShr(d, a, b) => {
                    let (x, y) = int2!(a, b);
                    w!(d, Value::Uint((x as u32).wrapping_shr(y as u32)));
                }
                Instr::BitAndK(d, a, k) => {
                    let x = int1!(a);
                    w!(d, Value::Int(x & k));
                }
                Instr::ShlK(d, a, k) => {
                    let x = int1!(a);
                    w!(d, Value::Int(x.wrapping_shl(k as u32)));
                }
                Instr::ShrK(d, a, k) => {
                    let x = int1!(a);
                    w!(d, Value::Int(x.wrapping_shr(k as u32)));
                }
                Instr::BitNot(d, a) => {
                    let x = int1!(a);
                    w!(d, Value::Int(!x));
                }
                Instr::Not(d, a) => w!(d, Value::Bool(!r!(a).truthy())),
                Instr::Compare(c, d, a, b) => {
                    let v = tri!(self.compare(c, r!(a), r!(b)));
                    w!(d, Value::Bool(v));
                }

                Instr::ToI(d, a) => {
                    let v = match r!(a) {
                        Value::Int(x) => *x,
                        Value::Number(x) => to_i32(*x),
                        a => tri!(self.to_int(a)),
                    };
                    w!(d, Value::Int(v));
                }
                Instr::ToU(d, a) => {
                    let v = match r!(a) {
                        Value::Int(x) => *x as u32,
                        Value::Uint(x) => *x,
                        Value::Number(x) => to_u32(*x),
                        a => tri!(self.to_int(a)) as u32,
                    };
                    w!(d, Value::Uint(v));
                }
                Instr::ToN(d, a) => {
                    let a = r!(a);
                    let v = if a.is_numeric() { a.clone() } else { Value::Number(tri!(self.to_num(a))) };
                    w!(d, v);
                }
                Instr::ToB(d, a) => w!(d, Value::Bool(r!(a).truthy())),
                Instr::ToS(d, a) => {
                    let v = tri!(self.to_str(r!(a)));
                    w!(d, Value::Str(v));
                }
                Instr::CoerceS(d, a) => {
                    let v = match r!(a) {
                        Value::Undefined | Value::Null => Value::Null,
                        Value::Str(s) => Value::Str(s.clone()),
                        a => Value::Str(tri!(self.to_str(a))),
                    };
                    w!(d, v);
                }
                Instr::CoerceO(d, a) => {
                    let v = match r!(a) {
                        Value::Undefined => Value::Null,
                        a => a.clone(),
                    };
                    w!(d, v);
                }
                Instr::Coerce(d, a, t) => {
                    let v = tri!(self.coerce(r!(a).clone(), code.types[t as usize]));
                    w!(d, v);
                }
                Instr::CoerceLate(d, a, mn) => {
                    let abc = Rc::clone(&self.avm.methods[method.0 as usize].abc);
                    let t = self.avm.type_of_mn(&abc, mn);
                    let a = r!(a).clone();
                    let v = match t {
                        Some(t) => tri!(self.coerce(a, t)),
                        None if a.is_nullish() => Value::Null,
                        None => {
                            let n = abc.mns[mn as usize].atom().map(|a| self.avm.names.str(a).to_string()).unwrap_or_default();
                            fail!(self.error("VerifyError", 1014, &format!("Class {n} could not be found.")))
                        }
                    };
                    w!(d, v);
                }
                Instr::AsType(d, a, t) => {
                    let v = if self.avm.is_type(r!(a), code.types[t as usize]) { r!(a).clone() } else { Value::Null };
                    w!(d, v);
                }
                Instr::IsType(d, a, t) => {
                    let v = self.avm.is_type(r!(a), code.types[t as usize]);
                    w!(d, Value::Bool(v));
                }
                Instr::AsLate(d, a, b) | Instr::IsLate(d, a, b) => {
                    let Some(c) = self.avm.as_class(r!(b)) else {
                        if r!(b).is_nullish() {
                            fail!(self.null_error(r!(b)));
                        }
                        fail!(self.type_error(1041, "The right-hand side of operator must be a class."));
                    };
                    let t = self.avm.class_ty(c);
                    let is = self.avm.is_type(r!(a), t);
                    let v = match i {
                        Instr::IsLate(..) => Value::Bool(is),
                        _ if is => r!(a).clone(),
                        _ => Value::Null,
                    };
                    w!(d, v);
                }
                Instr::InstanceOf(d, a, b) => {
                    let v = tri!(self.instance_of(r!(a), r!(b)));
                    w!(d, Value::Bool(v));
                }
                Instr::In(d, a, b) => {
                    let k = tri!(self.pkey(r!(b), r!(a)));
                    let v = tri!(self.has_pn(r!(b), &Pn::public(k)));
                    w!(d, Value::Bool(v));
                }
                Instr::TypeOf(d, a) => {
                    let v = self.type_of(r!(a));
                    let a = self.avm.names.atom(v);
                    w!(d, Value::Str(self.avm.names.str(a).clone()));
                }
                Instr::CheckNull(a) => {
                    if r!(a).is_nullish() {
                        fail!(self.null_error(r!(a)));
                    }
                }
                Instr::EscElem(d, a) => {
                    let s = tri!(self.to_str(r!(a)));
                    w!(d, Value::from(xml::escape_text(&s)));
                }
                Instr::EscAttr(d, a) => {
                    let s = tri!(self.to_str(r!(a)));
                    w!(d, Value::from(xml::escape_attr(&s)));
                }
                Instr::CheckFilter(a) => {
                    let ok = matches!(crate::props::native(self, r!(a)), Some(NativeData::Xml(_) | NativeData::XmlList(_)));
                    if !ok {
                        let c = self.avm.class_of(r!(a));
                        let n = self.avm.class_name(c);
                        fail!(self.type_error(1123, &format!("Filter operator not supported on type {n}.")));
                    }
                }

                // Slots
                Instr::GetSlot(d, a, s) => match r!(a) {
                    Value::Obj(o) => {
                        let v = self.avm.heap.get(*o).slots[s as usize].clone();
                        w!(d, v);
                    }
                    v => fail!(self.null_error(v)),
                },
                Instr::SetSlot(a, s, v) => match r!(a) {
                    Value::Obj(o) => {
                        let v = r!(v).clone();
                        self.avm.heap.get_mut(*o).slots[s as usize] = v;
                    }
                    v => fail!(self.null_error(v)),
                },
                Instr::GetSlotId(d, a, k) => match r!(a) {
                    Value::Obj(o) => {
                        let obj = self.avm.heap.get(*o);
                        let c = &self.avm.classes[obj.class.0 as usize];
                        let s = c.slot_ids.get(k as usize - 1).copied().unwrap_or(u32::MAX);
                        let v = obj.slots.get(s as usize).cloned().unwrap_or_default();
                        w!(d, v);
                    }
                    v => fail!(self.null_error(v)),
                },
                Instr::SetSlotId(a, k, v) => match r!(a) {
                    Value::Obj(o) => {
                        let class = self.avm.heap.get(*o).class;
                        let s = self.avm.classes[class.0 as usize].slot_ids.get(k as usize - 1).copied();
                        if let Some(s) = s.filter(|s| *s != u32::MAX) {
                            let v = tri!(self.coerce_slot(class, s, r!(v).clone()));
                            self.avm.heap.get_mut(*o).slots[s as usize] = v;
                        }
                    }
                    v => fail!(self.null_error(v)),
                },
                Instr::Outer(d, k) => {
                    let v = self.avm.frames.last().and_then(|f| f.scope.objs.get(k as usize)).map(|s| s.0.clone());
                    w!(d, v.unwrap_or_default());
                }
                Instr::FindDef(d, k) => {
                    let s = unsafe { (&*code.defs.get())[k as usize].script };
                    let g = match self.avm.scripts[s as usize].global {
                        Some(g) => g,
                        None => tri!(self.script_global(s)),
                    };
                    w!(d, Value::Obj(g));
                }
                Instr::GetDef(d, k) => {
                    let x = unsafe { &(&*code.defs.get())[k as usize] };
                    if let Some(v) = &x.cached {
                        w!(d, v.clone());
                    } else {
                        let (s, slot) = (x.script, x.slot.unwrap_or(0));
                        let g = tri!(self.script_global(s));
                        let v = self.avm.heap.get(g).slots[slot as usize].clone();
                        if self.avm.scripts[s as usize].state == RunState::Done && self.avm.as_class(&v).is_some() {
                            unsafe { (&mut *code.defs.get())[k as usize].cached = Some(v.clone()) };
                        }
                        w!(d, v);
                    }
                }
                Instr::Find { d, n, mn, strict } => {
                    // Run-time name parts are in d, d + 1.
                    let m = Rc::clone(&code.mns[mn as usize]);
                    let mut s = d;
                    let (nss, key) = tri!(self.runtime_name(&m, None, &mut s, base));
                    let pn = make_pn(&m, &nss, key);
                    let scopes = unsafe { std::slice::from_raw_parts(base.add(code.locals as usize), n as usize) };
                    let v = tri!(self.find_scope(&pn, scopes, strict));
                    w!(d, v);
                }

                // Properties by name
                Instr::GetProp(d, a, ic) => {
                    let o = r!(a);
                    let x = unsafe { &mut (&mut *code.ics.get())[ic as usize] };
                    if o.is_nullish() {
                        fail!(self.prop_null(o, &code.mns[x.mn as usize]));
                    }
                    let c = self.avm.class_of(o);
                    let hit = match lookup_ic(x, c) {
                        Some(h) => h,
                        None => match self.resolve(x, &code.mns[x.mn as usize], c, false) {
                            Some(h) => h,
                            None => {
                                let v = tri!(self.get_pn(o, &Pn::of(&code.mns[x.mn as usize])));
                                w!(d, v);
                                pc += 1;
                                continue;
                            }
                        },
                    };
                    match hit {
                        Hit::Slot(s) => {
                            let v = match o {
                                Value::Obj(o) => self.avm.heap.get(*o).slots[s as usize].clone(),
                                _ => Value::Undefined,
                            };
                            w!(d, v);
                        }
                        Hit::Get(g) => {
                            let e = &self.avm.classes[c.0 as usize].vtable[g as usize];
                            let (func, def) = (e.func, e.def);
                            let b = self.avm.sp;
                            unsafe { *stack.add(b) = o.clone() };
                            let scope = scope_of!(def);
                            call!(func, scope, b, 0, base_i + d as usize, None);
                        }
                        Hit::Method(m) => {
                            let v = self.bound_method(o, m);
                            w!(d, v);
                        }
                        Hit::Set(_) => {
                            let v = tri!(self.get_pn(o, &Pn::of(&code.mns[x.mn as usize])));
                            w!(d, v);
                        }
                        Hit::Dynamic => {
                            let mn = &code.mns[x.mn as usize];
                            let quick = match (o, mn.name) {
                                (Value::Obj(r), MnName::Name(a)) => {
                                    self.avm.heap.get(*r).dynamic().and_then(|m| m.get(Key::atom(a))).cloned()
                                }
                                _ => None,
                            };
                            let v = match quick {
                                Some(v) => v,
                                None => tri!(self.get_dynamic_pn(o, &Pn::of(mn))),
                            };
                            w!(d, v);
                        }
                    }
                }
                Instr::SetProp(a, v, ic) | Instr::InitProp(a, v, ic) => {
                    let init = matches!(i, Instr::InitProp(..));
                    let o = r!(a);
                    let x = unsafe { &mut (&mut *code.ics.get())[ic as usize] };
                    if o.is_nullish() {
                        fail!(self.prop_null(o, &code.mns[x.mn as usize]));
                    }
                    let c = self.avm.class_of(o);
                    let hit = match lookup_ic(x, c) {
                        Some(h) => Some(h),
                        None => self.resolve(x, &code.mns[x.mn as usize], c, true),
                    };
                    match (hit, o) {
                        (Some(Hit::Slot(s)), Value::Obj(r)) => {
                            let t = self.avm.classes[c.0 as usize].slot_ty[s as usize].get();
                            let v = r!(v).clone();
                            let v = match t {
                                Some(t) => tri!(self.coerce(v, t)),
                                None => tri!(self.coerce_slot(c, s, v)),
                            };
                            self.avm.heap.get_mut(*r).slots[s as usize] = v;
                        }
                        (Some(Hit::Set(g)), _) => {
                            let e = &self.avm.classes[c.0 as usize].vtable[g as usize];
                            let (func, def) = (e.func, e.def);
                            let b = self.avm.sp;
                            let x = r!(v).clone();
                            unsafe {
                                *stack.add(b) = o.clone();
                                *stack.add(b + 1) = x;
                            }
                            let scope = scope_of!(def);
                            // The result lands in a register above the frame.
                            call!(func, scope, b, 1, b, None);
                        }
                        (Some(Hit::Dynamic), _) => {
                            let v = r!(v).clone();
                            tri!(self.set_dynamic_pn(o, &Pn::of(&code.mns[x.mn as usize]), v));
                        }
                        _ => {
                            let v = r!(v).clone();
                            tri!(self.set_pn(o, &Pn::of(&code.mns[x.mn as usize]), v, init));
                        }
                    }
                }
                Instr::Len(d, a) => {
                    let n = match r!(a) {
                        Value::Str(s) => s.len(),
                        Value::Obj(o) => match &self.avm.heap.get(*o).native {
                            NativeData::Array(v) => v.len(),
                            NativeData::VecObj(v) => v.v.len(),
                            NativeData::VecInt(v) => v.v.len(),
                            NativeData::VecUint(v) => v.v.len(),
                            NativeData::VecNumber(v) => v.v.len(),
                            _ => 0,
                        },
                        v => fail!(self.null_error(v)),
                    };
                    w!(d, Value::Int(n as i32));
                }
                Instr::GetElem { d, o, i: x, mn } => {
                    let (ov, iv) = (r!(o), r!(x));
                    let idx = match iv {
                        Value::Int(i) if *i >= 0 => Some(*i as usize),
                        Value::Uint(i) => Some(*i as usize),
                        Value::Number(n) if *n >= 0.0 && *n == (*n as u32) as f64 && *n < 4294967295.0 => Some(*n as usize),
                        _ => None,
                    };
                    if let (Value::Obj(r), Some(i)) = (ov, idx) {
                        let v = match &self.avm.heap.get(*r).native {
                            NativeData::Array(v) => v.get(i).cloned(),
                            NativeData::VecObj(v) => v.v.get(i).cloned(),
                            NativeData::VecNumber(v) => v.v.get(i).map(|x| Value::Number(*x)),
                            NativeData::VecInt(v) => v.v.get(i).map(|x| Value::Int(*x)),
                            NativeData::VecUint(v) => v.v.get(i).map(|x| Value::Uint(*x)),
                            NativeData::Bytes(b) => Some(b.data.get(i).map(|x| Value::Int(*x as i32)).unwrap_or(Value::Undefined)),
                            _ => None,
                        };
                        if let Some(v) = v {
                            w!(d, v);
                            pc += 1;
                            continue;
                        }
                    }
                    let k = tri!(self.elem_key(ov, iv));
                    let v = tri!(self.get_pn(ov, &Pn::with(&code.mns[mn as usize], k)));
                    w!(d, v);
                }
                Instr::SetElem { o, i: x, v, mn } => {
                    let (ov, iv) = (r!(o), r!(x));
                    let idx = match iv {
                        Value::Int(i) if *i >= 0 => Some(*i as usize),
                        Value::Uint(i) => Some(*i as usize),
                        Value::Number(n) if *n >= 0.0 && *n == (*n as u32) as f64 && *n < 4294967295.0 => Some(*n as usize),
                        _ => None,
                    };
                    let v = r!(v);
                    if let (Value::Obj(r), Some(i)) = (ov, idx) {
                        let done = match (&mut self.avm.heap.get_mut(*r).native, v) {
                            (NativeData::Array(a), v) => match a.get_mut(i) {
                                Some(x) => {
                                    *x = v.clone();
                                    true
                                }
                                None => false,
                            },
                            (NativeData::Bytes(b), Value::Int(n)) => match b.data.get_mut(i) {
                                Some(x) => {
                                    *x = *n as u8;
                                    true
                                }
                                None => false,
                            },
                            (NativeData::VecNumber(a), v) => match (a.v.get_mut(i), v.num()) {
                                (Some(x), Some(n)) => {
                                    *x = n;
                                    true
                                }
                                _ => false,
                            },
                            (NativeData::VecInt(a), Value::Int(n)) => match a.v.get_mut(i) {
                                Some(x) => {
                                    *x = *n;
                                    true
                                }
                                None => false,
                            },
                            _ => false,
                        };
                        if done {
                            pc += 1;
                            continue;
                        }
                    }
                    let k = tri!(self.elem_key(ov, iv));
                    tri!(self.set_pn(ov, &Pn::with(&code.mns[mn as usize], k), v.clone(), false));
                }
                Instr::GetRt { s, mn } => {
                    let m = Rc::clone(&code.mns[mn as usize]);
                    let mut at = s + 1;
                    let (nss, key) = tri!(self.runtime_name(&m, Some(r!(s)), &mut at, base));
                    let v = tri!(self.get_pn(r!(s), &make_pn(&m, &nss, key)));
                    w!(s, v);
                }
                Instr::SetRt { s, v, mn } => {
                    let m = Rc::clone(&code.mns[mn as usize]);
                    let mut at = s + 1;
                    let (nss, key) = tri!(self.runtime_name(&m, Some(r!(s)), &mut at, base));
                    tri!(self.set_pn(r!(s), &make_pn(&m, &nss, key), r!(v).clone(), false));
                }
                Instr::Delete { d, s, mn } => {
                    let m = Rc::clone(&code.mns[mn as usize]);
                    let mut at = s + 1;
                    let (nss, key) = tri!(self.runtime_name(&m, Some(r!(s)), &mut at, base));
                    let v = tri!(self.delete_pn(r!(s), &make_pn(&m, &nss, key)));
                    w!(d, Value::Bool(v));
                }
                Instr::Descend { s, mn } => {
                    let m = Rc::clone(&code.mns[mn as usize]);
                    let mut at = s + 1;
                    let (nss, key) = tri!(self.runtime_name(&m, Some(r!(s)), &mut at, base));
                    let v = tri!(xml::descendants(self, r!(s), &make_pn(&m, &nss, key)));
                    w!(s, v);
                }

                // Calls
                Instr::CallVirt { s, n, disp } => {
                    let o = r!(s);
                    if o.is_nullish() {
                        fail!(self.null_error(o));
                    }
                    let c = self.avm.class_of(o);
                    let (func, def) = match self.avm.classes[c.0 as usize].vtable.get(disp as usize) {
                        Some(e) => (e.func, e.def),
                        None => fail!(self.type_error(1006, "value is not a function.")),
                    };
                    let scope = scope_of!(def);
                    call!(func, scope, base_i + s as usize, n, base_i + s as usize, None);
                }
                Instr::CallFn { s, n, f } => {
                    let e = &code.fns[f as usize];
                    if r!(s).is_nullish() {
                        fail!(self.null_error(r!(s)));
                    }
                    let scope = scope_of!(e.def);
                    call!(e.func, scope, base_i + s as usize, n, base_i + s as usize, None);
                }
                Instr::CallProp { s, n, ic } | Instr::CallLex { s, n, ic } => {
                    let o = r!(s);
                    let x = unsafe { &mut (&mut *code.ics.get())[ic as usize] };
                    let mn = &code.mns[x.mn as usize];
                    if o.is_nullish() {
                        fail!(self.prop_null(o, mn));
                    }
                    let c = self.avm.class_of(o);
                    let hit = match lookup_ic(x, c) {
                        Some(h) => Some(h),
                        None => self.resolve(x, mn, c, false),
                    };
                    let b = base_i + s as usize;
                    let f = match hit {
                        Some(Hit::Method(d)) => {
                            let e = &self.avm.classes[c.0 as usize].vtable[d as usize];
                            let (func, def) = (e.func, e.def);
                            let scope = scope_of!(def);
                            call!(func, scope, b, n, b, None);
                            pc += 1;
                            continue;
                        }
                        Some(Hit::Slot(k)) => self.slot(o, k as usize),
                        Some(Hit::Dynamic) => {
                            let special = match o {
                                Value::Obj(_) => self.avm.classes[c.0 as usize].proxy,
                                _ => false,
                            };
                            if special {
                                let v = tri!(self.call_dynamic_pn(o, &Pn::of(mn), args!(s, n)));
                                w!(s, v);
                                pc += 1;
                                continue;
                            }
                            let quick = match (o, mn.name) {
                                (Value::Obj(r), MnName::Name(a)) => {
                                    self.avm.heap.get(*r).dynamic().and_then(|m| m.get(Key::atom(a))).cloned()
                                }
                                _ => None,
                            };
                            match quick {
                                Some(v) => v,
                                None => tri!(self.get_dynamic_pn(o, &Pn::of(mn))),
                            }
                        }
                        _ => {
                            let v = tri!(self.call_pn(o, &Pn::of(mn), args!(s, n)));
                            w!(s, v);
                            pc += 1;
                            continue;
                        }
                    };
                    if matches!(i, Instr::CallLex { .. }) {
                        w!(s, Value::Null);
                    }
                    call_value!(f, b, n, b, {
                        mn.atom().map(|a| self.avm.names.str(a).to_string()).unwrap_or_default()
                    });
                }
                Instr::CallRt { s, n, mn } => {
                    let m = Rc::clone(&code.mns[mn as usize]);
                    let mut at = s + 1;
                    let (nss, key) = tri!(self.runtime_name(&m, Some(r!(s)), &mut at, base));
                    let o = r!(s).clone();
                    let a = unsafe { std::slice::from_raw_parts(base.add(at as usize), n as usize) }.to_vec();
                    let v = tri!(self.call_pn(&o, &make_pn(&m, &nss, key), &a));
                    w!(s, v);
                }
                Instr::Call { s, n } => {
                    let f = r!(s).clone();
                    let b = base_i + s as usize;
                    call_value!(f, b + 1, n, b, String::from("value"));
                }
                Instr::Construct { s, n } => {
                    let f = r!(s).clone();
                    construct!(f, s, n);
                }
                Instr::ConstructProp { s, n, ic } => {
                    let o = r!(s);
                    let x = unsafe { &mut (&mut *code.ics.get())[ic as usize] };
                    let mn = &code.mns[x.mn as usize];
                    if o.is_nullish() {
                        fail!(self.prop_null(o, mn));
                    }
                    let c = self.avm.class_of(o);
                    let hit = match lookup_ic(x, c) {
                        Some(h) => Some(h),
                        None => self.resolve(x, mn, c, false),
                    };
                    let f = match hit {
                        Some(Hit::Slot(k)) => self.slot(o, k as usize),
                        _ => tri!(self.get_pn(o, &Pn::of(mn))),
                    };
                    if matches!(f, Value::Undefined) {
                        fail!(self.type_error(1007, "Instantiation attempted on a non-constructor."));
                    }
                    construct!(f, s, n);
                }
                Instr::ConstructRt { s, n, mn } => {
                    let m = Rc::clone(&code.mns[mn as usize]);
                    let mut at = s + 1;
                    let (nss, key) = tri!(self.runtime_name(&m, Some(r!(s)), &mut at, base));
                    let f = tri!(self.get_pn(r!(s), &make_pn(&m, &nss, key)));
                    let a = unsafe { std::slice::from_raw_parts(base.add(at as usize), n as usize) }.to_vec();
                    let v = tri!(self.construct(&f, &a));
                    w!(s, v);
                }
                Instr::ConstructSuper { s, n, class } => {
                    if r!(s).is_nullish() {
                        fail!(self.null_error(r!(s)));
                    }
                    if let Some(e) = &self.avm.classes[class as usize].ctor {
                        let (func, def) = (e.func, e.def);
                        let scope = scope_of!(def);
                        call!(func, scope, base_i + s as usize, n, base_i + s as usize, None);
                    }
                }
                Instr::ApplyType { s, n } => {
                    let v = tri!(self.apply_type(r!(s), args!(s, n)));
                    w!(s, v);
                }
                Instr::NewObject { s, n } => {
                    let o = self.avm.new_object();
                    for k in 0..n {
                        let key = tri!(self.pkey(&Value::Null, r!(s + k * 2)));
                        let key = self.key_of(key);
                        let v = r!(s + k * 2 + 1).clone();
                        self.avm.heap.get_mut(o).dynamic_mut().set(key, v);
                    }
                    w!(s, Value::Obj(o));
                }
                Instr::NewArray { s, n } => {
                    let v = unsafe { std::slice::from_raw_parts(base.add(s as usize), n as usize) }.to_vec();
                    let a = self.avm.new_array(v);
                    w!(s, a);
                }
                Instr::NewClass { d, n, class } => {
                    let scope = self.capture(code, base, n);
                    let abc = Rc::clone(&self.avm.methods[method.0 as usize].abc);
                    let v = tri!(self.new_class(&abc, class, scope));
                    w!(d, v);
                }
                Instr::NewFunction { d, n, method: m } => {
                    let scope = self.capture(code, base, n);
                    let name = self.avm.methods[m as usize].name;
                    let f = self.avm.new_function(Func::Abc(MethodId(m)), scope, None, None, name);
                    w!(d, Value::Obj(f));
                }
                Instr::NewActivation(d) => {
                    let o = self.avm.alloc(code.activation.unwrap_or_default(), NativeData::None);
                    w!(d, Value::Obj(o));
                }
                Instr::NewCatch(d, c) => {
                    let o = self.avm.alloc(ClassId(c), NativeData::None);
                    w!(d, Value::Obj(o));
                }

                // Control flow
                Instr::Jump(t) => {
                    pc = t as usize;
                    continue;
                }
                Instr::Loop(t) => {
                    tick!();
                    pc = t as usize;
                    continue;
                }
                Instr::BrTrue(a, t) => {
                    if r!(a).truthy() {
                        pc = t as usize;
                        continue;
                    }
                }
                Instr::BrFalse(a, t) => {
                    if !r!(a).truthy() {
                        pc = t as usize;
                        continue;
                    }
                }
                Instr::BrLtI(a, b, t) => br_i!(a, b, t, <),
                Instr::BrLeI(a, b, t) => br_i!(a, b, t, <=),
                Instr::BrGtI(a, b, t) => br_i!(a, b, t, >),
                Instr::BrGeI(a, b, t) => br_i!(a, b, t, >=),
                Instr::BrEqI(a, b, t) => br_i!(a, b, t, ==),
                Instr::BrNeI(a, b, t) => br_i!(a, b, t, !=),
                Instr::BrLt(a, b, t) => br_c!(a, b, t, Cmp::Lt, <, false),
                Instr::BrLe(a, b, t) => br_c!(a, b, t, Cmp::Le, <=, false),
                Instr::BrGt(a, b, t) => br_c!(a, b, t, Cmp::Gt, >, false),
                Instr::BrGe(a, b, t) => br_c!(a, b, t, Cmp::Ge, >=, false),
                Instr::BrNotLt(a, b, t) => br_c!(a, b, t, Cmp::NotLt, <, true),
                Instr::BrNotLe(a, b, t) => br_c!(a, b, t, Cmp::NotLe, <=, true),
                Instr::BrNotGt(a, b, t) => br_c!(a, b, t, Cmp::NotGt, >, true),
                Instr::BrNotGe(a, b, t) => br_c!(a, b, t, Cmp::NotGe, >=, true),
                Instr::BrEq(a, b, t) => br_c!(a, b, t, Cmp::Eq, ==, false),
                Instr::BrNe(a, b, t) => br_c!(a, b, t, Cmp::Ne, !=, false),
                Instr::BrSEq(a, b, t) => br_c!(a, b, t, Cmp::StrictEq, ==, false),
                Instr::BrSNe(a, b, t) => br_c!(a, b, t, Cmp::StrictNe, !=, false),
                Instr::Switch(a, k) => {
                    let x = int1!(a);
                    let t = &code.switches[k as usize];
                    pc = match usize::try_from(x).ok().and_then(|x| t.cases.get(x)) {
                        Some(t) => *t as usize,
                        None => t.default as usize,
                    };
                    tick!();
                    continue;
                }
                Instr::Return(_) | Instr::ReturnVoid => {
                    let v = match i {
                        Instr::Return(a) => match code.ret {
                            Param::Late(mn) => {
                                let abc = Rc::clone(&self.avm.methods[method.0 as usize].abc);
                                let v = r!(a).clone();
                                match self.avm.type_of_mn(&abc, mn) {
                                    Some(t) => tri!(self.coerce(v, t)),
                                    None => v,
                                }
                            }
                            _ => r!(a).clone(),
                        },
                        _ => Value::Undefined,
                    };
                    let Some(f) = self.leave() else {
                        return Ok(v);
                    };
                    let v = f.made.map(Value::Obj).unwrap_or(v);
                    if self.avm.frames.len() == floor {
                        return Ok(v);
                    }
                    unsafe { *stack.add(f.dst) = v };
                    load_frame!();
                    continue;
                }
                Instr::Throw(a) => {
                    let v = r!(a).clone();
                    fail!(Avm2Error::Thrown(v));
                }

                // Iteration
                Instr::HasNext2 { d, obj, idx } => {
                    let from = int1!(idx).max(0) as u32;
                    let n = tri!(self.next_index(r!(obj), from));
                    w!(idx, Value::Int(n as i32));
                    if n == 0 {
                        w!(obj, Value::Null);
                    }
                    w!(d, Value::Bool(n != 0));
                }
                Instr::HasNext(d, a, b) => {
                    let from = int1!(b).max(0) as u32;
                    let n = tri!(self.next_index(r!(a), from));
                    w!(d, Value::Int(n as i32));
                }
                Instr::NextName(d, a, b) => {
                    let k = int1!(b).max(0) as u32;
                    let v = tri!(self.next_name(r!(a), k));
                    w!(d, v);
                }
                Instr::NextValue(d, a, b) => {
                    let k = int1!(b).max(0) as u32;
                    let v = tri!(self.next_value(r!(a), k));
                    w!(d, v);
                }

                Instr::Load(k, d, a) => {
                    let at = int1!(a) as u32 as usize;
                    let v = match self.memory(method).and_then(|m| mem_load(m, k, at)) {
                        Some(v) => v,
                        None => fail!(self.range_error(1506, "The specified range is invalid.")),
                    };
                    w!(d, v);
                }
                Instr::Store(k, v, a) => {
                    let at = int1!(a) as u32 as usize;
                    let x = match k {
                        MemKind::F32 | MemKind::F64 => Value::Number(tri!(self.to_num(r!(v)))),
                        _ => Value::Int(int1!(v)),
                    };
                    if self.memory(method).and_then(|m| mem_store(m, k, at, &x)).is_none() {
                        fail!(self.range_error(1506, "The specified range is invalid."));
                    }
                }
                Instr::SignExt(k, d, a) => {
                    let x = int1!(a);
                    let sh = 32 - k as u32;
                    w!(d, Value::Int((x << sh) >> sh));
                }
            }
            pc += 1;
        }
    }

    fn compare(&mut self, c: Cmp, a: &Value, b: &Value) -> Res<bool> {
        if let (Some(x), Some(y)) = (a.num(), b.num()) {
            return Ok(match c {
                Cmp::Eq | Cmp::StrictEq => x == y,
                Cmp::Ne | Cmp::StrictNe => x != y,
                Cmp::Lt => x < y,
                Cmp::Le => x <= y,
                Cmp::Gt => x > y,
                Cmp::Ge => x >= y,
                Cmp::NotLt => !(x < y),
                Cmp::NotLe => !(x <= y),
                Cmp::NotGt => !(x > y),
                Cmp::NotGe => !(x >= y),
            });
        }
        Ok(match c {
            Cmp::Eq => self.loose_eq(a, b)?,
            Cmp::Ne => !self.loose_eq(a, b)?,
            Cmp::StrictEq => self.strict_eq(a, b),
            Cmp::StrictNe => !self.strict_eq(a, b),
            Cmp::Lt => self.less(a, b)? == Some(true),
            Cmp::Gt => self.less(b, a)? == Some(true),
            Cmp::Le => self.less(b, a)? == Some(false),
            Cmp::Ge => self.less(a, b)? == Some(false),
            Cmp::NotLt => self.less(a, b)? != Some(true),
            Cmp::NotGt => self.less(b, a)? != Some(true),
            Cmp::NotLe => self.less(b, a)? != Some(false),
            Cmp::NotGe => self.less(a, b)? != Some(false),
        })
    }

    #[cold]
    fn prop_null(&mut self, o: &Value, _mn: &Mn) -> Avm2Error {
        self.null_error(o)
    }

    fn elem_key(&mut self, o: &Value, i: &Value) -> Res<PKey> {
        if o.is_nullish() {
            return Err(self.null_error(o));
        }
        self.pkey(o, i)
    }

    /// Fills a cache entry for a class, or `None` for objects that go
    /// their own way (XML) and names an access cannot cache.
    fn resolve(&mut self, ic: &mut Ic, mn: &Mn, c: ClassId, set: bool) -> Option<Hit> {
        let k = &self.avm.known;
        if c == k.xml || c == k.xml_list || mn.attr || mn.name == MnName::Any {
            return None;
        }
        let h = match self.find_trait(c, &Pn::of(mn)) {
            Some(Prop::Slot(s)) => {
                if set && self.avm.class(c).slots[s as usize].is_const {
                    return None;
                }
                Hit::Slot(s)
            }
            Some(Prop::Method(_)) if set => return None,
            Some(Prop::Method(d)) => Hit::Method(d),
            Some(Prop::Accessor { get, set: s }) => match (set, get, s) {
                (false, Some(g), _) => Hit::Get(g),
                (true, _, Some(s)) => Hit::Set(s),
                _ => return None,
            },
            None => {
                // Names that spell an index are kept as one.
                if let MnName::Name(a) = mn.name {
                    if self.avm.names.str(a).as_index().is_some() {
                        return None;
                    }
                }
                Hit::Dynamic
            }
        };
        let n = ic.n as usize;
        if n < IC_WAYS {
            ic.entries[n] = (c, h);
            ic.n += 1;
        }
        Some(h)
    }

    /// Reads a multiname's run-time parts from registers `at`…; returns
    /// the namespaces and the name, with `at` past them.
    fn runtime_name(
        &mut self,
        m: &Mn,
        o: Option<&Value>,
        at: &mut R,
        base: *mut Value,
    ) -> Res<(Vec<crate::names::NsId>, PKey)> {
        // SAFETY: the registers are in the current frame.
        let reg = |i: R| unsafe { (*base.add(i as usize)).clone() };
        let mut nss = m.nss().to_vec();
        if m.ns == MnNs::Runtime {
            let v = reg(*at);
            *at += 1;
            nss = vec![xml::namespace_id(self, &v)?];
        }
        let key = match m.name {
            MnName::Name(a) => PKey::Atom(a),
            MnName::Any => PKey::Any,
            MnName::Runtime => {
                let v = reg(*at);
                *at += 1;
                if let Some((ns, local)) = xml::qname_parts(self, &v) {
                    if let Some(ns) = ns {
                        nss = vec![ns];
                    }
                    local
                } else {
                    let s = matches!(&v, Value::Str(s) if s.eq_str("*"));
                    if s && m.ns != MnNs::Runtime && o.is_some_and(|o| matches!(crate::props::native(self, o), Some(NativeData::Xml(_) | NativeData::XmlList(_)))) {
                        PKey::Any
                    } else {
                        self.pkey(o.unwrap_or(&Value::Null), &v)?
                    }
                }
            }
        };
        Ok((nss, key))
    }

    /// `findproperty` at run time.
    fn find_scope(&mut self, pn: &Pn, scopes: &[Value], strict: bool) -> Res<Value> {
        let outer = self.avm.frames.last().map(|f| Rc::clone(&f.scope)).unwrap_or_default();
        let has = |cx: &mut Cx, v: &Value, with: bool| -> Res<bool> {
            if v.is_nullish() {
                return Ok(false);
            }
            let c = cx.avm.class_of(v);
            if cx.find_trait(c, pn).is_some() {
                return Ok(true);
            }
            if with { cx.has_pn(v, pn) } else { Ok(false) }
        };
        // Which local scopes are `with` is not kept; only plain objects
        // are ever worth asking for their dynamic properties.
        for v in scopes.iter().rev() {
            let with = matches!(v, Value::Obj(o) if !matches!(self.avm.heap.get(*o).native, NativeData::Class(_)));
            if has(self, v, with)? {
                return Ok(v.clone());
            }
        }
        for (i, (v, with)) in outer.objs.iter().enumerate().rev() {
            if has(self, v, *with || i == 0)? {
                return Ok(v.clone());
            }
        }
        let m = self.avm.frames.last().map(|f| f.method);
        let domain = m.map(|m| self.avm.methods[m.0 as usize].abc.domain).unwrap_or(crate::domain::PLAYER);
        if let PKey::Atom(a) = pn.key {
            if let Some((s, _)) = self.avm.find_def(domain, a, pn.nss) {
                return Ok(Value::Obj(self.script_global(s)?));
            }
        }
        if strict {
            let n = self.key_name(pn.key);
            return Err(self.ref_error(1065, &format!("Variable {n} is not defined.")));
        }
        Ok(match (outer.objs.first(), scopes.first()) {
            (Some(g), _) => g.0.clone(),
            (None, Some(v)) => v.clone(),
            _ => Value::Null,
        })
    }

    /// The scope chain at this point: the captured one, then the local.
    fn capture(&mut self, code: &Code, base: *mut Value, n: R) -> Rc<Scope> {
        let Some(f) = self.avm.frames.last() else {
            return Rc::default();
        };
        if n == 0 {
            return Rc::clone(&f.scope);
        }
        let mut objs = f.scope.objs.clone();
        for k in 0..n as usize {
            // SAFETY: scope registers of the current frame.
            objs.push((unsafe { (*base.add(code.locals as usize + k)).clone() }, false));
        }
        Rc::new(Scope { objs })
    }

    /// `newclass`: makes the class object and runs its static initialiser.
    fn new_class(&mut self, abc: &Rc<crate::link::Abc>, i: u32, scope: Rc<Scope>) -> Res<Value> {
        let Some(id) = self.avm.link_class(abc, i) else {
            let n = abc.file.instances.get(i as usize).and_then(|x| abc.mns.get(x.super_name as usize));
            let n = n.and_then(|m| m.atom()).map(|a| self.avm.names.str(a).to_string()).unwrap_or_default();
            return Err(self.error("VerifyError", 1014, &format!("Class {n} could not be found.")));
        };
        let o = self.avm.make_class_object(id);
        let meta = self.avm.class(id).meta;
        let mut objs = scope.objs.clone();
        objs.push((Value::Obj(o), false));
        self.avm.classes[id.0 as usize].scope = Rc::new(Scope { objs });
        self.avm.classes[meta.0 as usize].scope = Rc::clone(&scope);
        // The class is visible on its script's global while its
        // initialiser runs.
        if let Some(m) = self.avm.class(meta).cinit {
            self.invoke(Func::Abc(m), &scope, &Value::Obj(o), &[])?;
        }
        Ok(Value::Obj(o))
    }

    fn apply_type(&mut self, f: &Value, a: &[Value]) -> Res<Value> {
        if self.avm.as_class(f) != Some(self.avm.known.vector) {
            return Err(self.type_error(1127, "Type application attempted on a non-parameterized type."));
        }
        let t = match a.first() {
            None | Some(Value::Null | Value::Undefined) => Ty::Any,
            Some(v) => match self.avm.as_class(v) {
                Some(c) => self.avm.class_ty(c),
                None => Ty::Any,
            },
        };
        let c = self.avm.vector_class(t);
        Ok(self.avm.class(c).object.into())
    }

    /// The domain memory of the running code.
    fn memory(&mut self, m: MethodId) -> Option<&mut [u8]> {
        let d = self.avm.methods[m.0 as usize].abc.domain;
        let domain = &mut self.avm.domains[d.0 as usize];
        let Some(o) = domain.memory else {
            let scratch = domain.scratch.get_or_insert_with(|| Box::new([0; crate::domain::MIN_DOMAIN_MEMORY_LENGTH]));
            return Some(scratch.as_mut_slice());
        };
        match &mut self.avm.heap.get_mut(o).native {
            NativeData::Bytes(b) => Some(&mut b.data),
            _ => None,
        }
    }
}

#[inline(always)]
fn fits_fast(avm: &Avm2, v: &Value, t: Ty) -> bool {
    match (t, v) {
        (Ty::Any, _) => true,
        (Ty::Int, Value::Int(_)) => true,
        (Ty::Uint, Value::Uint(_)) => true,
        (Ty::Number, Value::Number(_) | Value::Int(_) | Value::Uint(_)) => true,
        (Ty::Boolean, Value::Bool(_)) => true,
        (Ty::String, Value::Str(_) | Value::Null) => true,
        (Ty::Class(_), Value::Null) => true,
        (Ty::Class(c), Value::Obj(o)) => avm.heap.get(*o).class == c || c == avm.known.object,
        _ => false,
    }
}

#[inline(always)]
fn lookup_ic(ic: &Ic, c: ClassId) -> Option<Hit> {
    let n = ic.n as usize;
    if n == 0 {
        return None;
    }
    if ic.entries[0].0 == c {
        return Some(ic.entries[0].1);
    }
    for k in 1..n {
        if ic.entries[k].0 == c {
            return Some(ic.entries[k].1);
        }
    }
    None
}

fn make_pn<'a>(m: &Mn, nss: &'a [crate::names::NsId], key: PKey) -> Pn<'a> {
    Pn {
        key,
        nss,
        any_ns: m.ns == MnNs::Any,
        public: m.public || nss.contains(&crate::names::PUBLIC),
        attr: m.attr,
    }
}

fn same_scopes(avm: &Avm2, c: &Code, scope: &Scope) -> bool {
    c.outer.len() == scope.objs.len() && c.outer.iter().zip(&scope.objs).all(|(c, (v, _))| avm.class_of(v) == *c)
}

fn mem_load(m: &[u8], k: MemKind, at: usize) -> Option<Value> {
    let m = m.get(at..)?;
    Some(match k {
        MemKind::I8 => Value::Int(*m.first()? as i32),
        MemKind::I16 => Value::Int(u16::from_le_bytes(m.get(..2)?.try_into().ok()?) as i32),
        MemKind::I32 => Value::Int(i32::from_le_bytes(m.get(..4)?.try_into().ok()?)),
        MemKind::F32 => Value::Number(f32::from_le_bytes(m.get(..4)?.try_into().ok()?) as f64),
        MemKind::F64 => Value::Number(f64::from_le_bytes(m.get(..8)?.try_into().ok()?)),
    })
}

fn mem_store(m: &mut [u8], k: MemKind, at: usize, v: &Value) -> Option<()> {
    let m = m.get_mut(at..)?;
    let n = v.prim_number();
    match k {
        MemKind::I8 => *m.first_mut()? = to_i32(n) as u8,
        MemKind::I16 => m.get_mut(..2)?.copy_from_slice(&(to_i32(n) as u16).to_le_bytes()),
        MemKind::I32 => m.get_mut(..4)?.copy_from_slice(&to_i32(n).to_le_bytes()),
        MemKind::F32 => m.get_mut(..4)?.copy_from_slice(&(n as f32).to_le_bytes()),
        MemKind::F64 => m.get_mut(..8)?.copy_from_slice(&n.to_le_bytes()),
    }
    Some(())
}

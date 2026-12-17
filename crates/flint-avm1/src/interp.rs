//! The interpreter: an explicit frame stack (script-to-script calls never
//! recurse in Rust), scope chains, with/try, registers, and the timeout and
//! recursion limits.

use std::cell::OnceCell;
use std::rc::Rc;

use flint_heap::{Atom, ObjRef};

use crate::compile::{self, CatchTarget, Code, FuncDef, Instr, TryInfo, TryMark};
use crate::object::{DONT_ENUM, Func, Kind, ScriptFunc};
use crate::ops::root_of;
use crate::value::{AvmStr, Value, to_i32, to_u32};
use crate::{Avm1, Avm1Error, Avm1Host, BlockRef, ClipProp, DisplayId, FrameRef, LoadKind, LoadTarget, Queued, Res};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    Global,
    Target,
    Local,
    With,
}

pub struct ScopeNode {
    pub obj: ObjRef,
    pub kind: ScopeKind,
    pub parent: Option<Scope>,
}

pub type Scope = Rc<ScopeNode>;

pub trait TraceScope {
    fn trace(&self, out: &mut Vec<ObjRef>);
}

impl TraceScope for Scope {
    fn trace(&self, out: &mut Vec<ObjRef>) {
        let mut cur = Some(self);
        while let Some(s) = cur {
            out.push(s.obj);
            cur = s.parent.as_ref();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum RetMode {
    Push,
    Discard,
    /// Store in `Avm1::ret` for the Rust caller.
    Rust,
    /// A script constructor: the result is this object.
    Construct(ObjRef),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum TryState {
    Try,
    Catch,
    Finally,
}

struct Handler {
    info: Rc<TryInfo>,
    state: TryState,
    pending: Option<Value>,
    stack_len: usize,
    withs: usize,
}

pub(crate) struct Frame {
    code: Rc<Code>,
    pc: usize,
    scope: Scope,
    /// The scope before any SetTarget.
    orig_scope: Scope,
    /// With blocks: (object, start, end byte offsets).
    withs: Vec<(Option<ObjRef>, u32, u32)>,
    tries: Vec<Handler>,
    regs: Vec<Value>,
    this: Value,
    /// The clip the code belongs to.
    base: Option<DisplayId>,
    /// tellTarget's clip; None while it is the base.
    target: Option<DisplayId>,
    version: u8,
    /// The constant pool in force, for `PushConst`.
    pool: Rc<[AvmStr]>,
    stack_base: usize,
    ret: RetMode,
    callee: Option<ObjRef>,
    /// Frame code (not a function): stops when its clip is removed.
    is_frame_code: bool,
}

impl Frame {
    pub(crate) fn trace(&self, out: &mut Vec<ObjRef>) {
        self.scope.trace(out);
        self.orig_scope.trace(out);
        for (o, _, _) in &self.withs {
            if let Some(o) = o {
                out.push(*o);
            }
        }
        for h in &self.tries {
            if let Some(Value::Object(o)) = &h.pending {
                out.push(*o);
            }
        }
        for r in &self.regs {
            if let Value::Object(o) = r {
                out.push(*o);
            }
        }
        if let Value::Object(o) = &self.this {
            out.push(*o);
        }
        if let Some(c) = self.callee {
            out.push(c);
        }
        if let RetMode::Construct(o) = self.ret {
            out.push(o);
        }
    }
}

enum Flow {
    Next,
    /// The frame stack changed (call, return, throw handled).
    Switch,
}

/// Instructions between deadline checks.
const CHECK_EVERY: u32 = 4096;
/// Values on the stack before a script counts as stuck.
const MAX_STACK: usize = 1 << 22;

impl Avm1 {
    fn code_for(&mut self, host: &mut dyn Avm1Host, b: BlockRef, version: u8, pool: Option<Rc<[AvmStr]>>) -> Rc<Code> {
        if pool.is_none() {
            if let Some(c) = self.cache.get(&b) {
                return c.clone();
            }
        }
        let bytes = host.action_bytes(b).unwrap_or_default();
        let pool = pool.unwrap_or_else(|| self.empty_pool.clone());
        let code = Rc::new(compile::compile(&bytes, b, version, pool, &mut self.atoms, &|at| host.movie_bytes(b.swf, at)));
        self.cache.insert(b, code.clone());
        code
    }

    fn func_code(&mut self, host: &mut dyn Avm1Host, def: &Rc<FuncDef>) -> Rc<Code> {
        if let Some(c) = def.code.get() {
            return c.clone();
        }
        let bytes = host.action_bytes(def.body).unwrap_or_default();
        let code = Rc::new(compile::compile(&bytes, def.body, def.version, def.pool.clone(), &mut self.atoms, &|at| host.movie_bytes(def.body.swf, at)));
        let _ = def.code.set(code.clone());
        code
    }

    fn global_scope(&self) -> Scope {
        Rc::clone(&self.global_scope)
    }

    /// Runs one action block on `clip` to completion (frame scripts,
    /// clip events, button actions). Errors are reported, not returned:
    /// a timeout aborts the block, an uncaught throw is traced.
    pub fn run_block(&mut self, host: &mut dyn Avm1Host, block: BlockRef, clip: DisplayId) -> Res<()> {
        if !host.alive(clip) {
            return Ok(());
        }
        let version = host.version_of(clip);
        let code = self.code_for(host, block, version, None);
        let obj = self.clip_object(host, clip);
        let scope = Rc::new(ScopeNode { obj, kind: ScopeKind::Target, parent: Some(self.global_scope()) });
        let base = self.frames.len();
        self.frames.push(Frame {
            code,
            pc: 0,
            scope: scope.clone(),
            orig_scope: scope,
            withs: Vec::new(),
            tries: Vec::new(),
            regs: vec![Value::Undefined; 4],
            this: Value::Object(obj),
            base: Some(clip),
            target: None,
            version,
            pool: self.last_pool.clone(),
            stack_base: self.stack.len(),
            ret: RetMode::Discard,
            callee: None,
            is_frame_code: true,
        });
        let top = base == 0 && self.reentry == 0;
        if top {
            self.deadline = host.wall_ms() + self.timeout_ms;
        }
        let r = self.run(host, base);
        if r.is_err() {
            self.unwind_to(base);
        }
        if top { self.report(host, r) } else { r }
    }

    /// Runs `f` inside an empty frame whose base and scope are `clip`, as
    /// a text field's `variable` resolves.
    fn in_clip_frame<R>(&mut self, host: &mut dyn Avm1Host, clip: DisplayId, f: impl FnOnce(&mut Self, &mut dyn Avm1Host, usize) -> R) -> R {
        let version = host.version_of(clip);
        let obj = self.clip_object(host, clip);
        let scope = Rc::new(ScopeNode { obj, kind: ScopeKind::Target, parent: Some(self.global_scope()) });
        let fi = self.frames.len();
        let saved = self.version;
        self.version = version;
        self.frames.push(Frame {
            code: Rc::clone(&self.empty_code),
            pc: 0,
            scope: scope.clone(),
            orig_scope: scope,
            withs: Vec::new(),
            tries: Vec::new(),
            regs: Vec::new(),
            this: Value::Object(obj),
            base: Some(clip),
            target: None,
            version,
            pool: self.last_pool.clone(),
            stack_base: self.stack.len(),
            ret: RetMode::Discard,
            callee: None,
            is_frame_code: false,
        });
        let r = f(self, host, fi);
        self.frames.truncate(fi);
        self.version = saved;
        r
    }

    /// A variable path (`score`, `_root.a.b`, `/a:b`) read from `clip`'s
    /// timeline, as a bound text field reads it. Getters run.
    pub fn clip_var(&mut self, host: &mut dyn Avm1Host, clip: DisplayId, name: &str) -> Option<Value> {
        if !host.alive(clip) {
            return None;
        }
        let top = self.frames.is_empty() && self.reentry == 0;
        if top {
            self.deadline = host.wall_ms() + self.timeout_ms;
        }
        self.in_clip_frame(host, clip, |avm, host, fi| {
            let swf5 = avm.version >= 5;
            let sep = if swf5 { name.rfind([':', '.']) } else { name.rfind(':') };
            let (path, var) = match sep {
                Some(i) => (&name[..i], &name[i + 1..]),
                None => ("", name),
            };
            let o = avm.frames[fi].scope.obj;
            let t = avm.resolve_target_path(host, fi, o, path, true).ok()??;
            let a = avm.atoms.intern(var);
            if !avm.has_property(host, t, a) {
                return None;
            }
            avm.get(host, t, a).ok()
        })
    }

    /// The text of `clip_var`, or None when the variable is undefined.
    pub fn clip_var_string(&mut self, host: &mut dyn Avm1Host, clip: DisplayId, name: &str) -> Option<String> {
        let v = self.clip_var(host, clip, name)?;
        if matches!(v, Value::Undefined) {
            return None;
        }
        self.in_clip_frame(host, clip, |avm, host, _| avm.to_string(host, &v).ok()).map(|s| s.to_string())
    }

    /// Sets a text field's bound variable on `clip`'s timeline.
    pub fn set_clip_var(&mut self, host: &mut dyn Avm1Host, clip: DisplayId, name: &str, v: &str) {
        if !host.alive(clip) {
            return;
        }
        let top = self.frames.is_empty() && self.reentry == 0;
        if top {
            self.deadline = host.wall_ms() + self.timeout_ms;
        }
        let value = Value::str(v);
        let r = self.in_clip_frame(host, clip, |avm, host, fi| avm.set_variable(host, fi, name, value));
        if top {
            let _ = self.report(host, r);
        }
    }

    /// Calls a function from the host (timers, events, listeners) with the
    /// same error handling as `run_block`.
    pub fn call_top(&mut self, host: &mut dyn Avm1Host, f: Value, this: Value, args: &[Value]) -> Value {
        let top = self.frames.is_empty() && self.reentry == 0;
        if top {
            self.deadline = host.wall_ms() + self.timeout_ms;
            if let Some(d) = self.clip_of(host, &this) {
                self.version = host.version_of(d);
            }
        }
        let r = self.call(host, f, this, args);
        match r {
            Ok(v) => v,
            Err(e) => {
                if top {
                    let _ = self.report(host, Err(e));
                }
                Value::Undefined
            }
        }
    }

    /// Calls `obj.name()` if it is a function (event handlers).
    pub fn call_handler(&mut self, host: &mut dyn Avm1Host, obj: ObjRef, name: Atom, args: &[Value]) -> Value {
        let top = self.frames.is_empty() && self.reentry == 0;
        if top {
            self.deadline = host.wall_ms() + self.timeout_ms;
            if let Some(d) = self.clip_id(obj) {
                if host.alive(d) {
                    self.version = host.version_of(d);
                }
            }
        }
        let f = match self.get(host, obj, name) {
            Ok(f) => f,
            Err(e) => {
                if top {
                    let _ = self.report(host, Err(e));
                }
                return Value::Undefined;
            }
        };
        if !self.is_function(&f) {
            return Value::Undefined;
        }
        self.call_top(host, f, Value::Object(obj), args)
    }

    fn report(&mut self, host: &mut dyn Avm1Host, r: Res<()>) -> Res<()> {
        match r {
            Ok(()) => Ok(()),
            Err(Avm1Error::Timeout) => {
                self.errors.push(("script-timeout".into(), "A script ran too long and was aborted".into()));
                self.stack.clear();
                Ok(())
            }
            Err(Avm1Error::RecursionLimit) => {
                self.errors.push(("script-recursion".into(), "256 levels of recursion were exceeded".into()));
                self.stack.clear();
                Ok(())
            }
            Err(Avm1Error::Thrown(v)) => {
                let s = self.to_string(host, &v).map(|s| s.to_string()).unwrap_or_default();
                host.trace(&format!("Uncaught exception: {s}"));
                Ok(())
            }
        }
    }

    pub(crate) fn unwind_to(&mut self, base: usize) {
        if self.frames.len() > base {
            let sb = self.frames[base].stack_base;
            self.frames.truncate(base);
            self.stack.truncate(sb);
        }
    }

    /// Runs the queued actions (constructors first) until none are left.
    pub fn run_queue(&mut self, host: &mut dyn Avm1Host) {
        let mut guard = 0u32;
        loop {
            guard += 1;
            if guard > 100_000 {
                self.queue.clear();
                self.construct_queue.clear();
                break;
            }
            self.pull(host);
            let q = match self.construct_queue.pop_front() {
                Some(q) => q,
                None => match self.queue.pop_front() {
                    Some(q) => q,
                    None => break,
                },
            };
            // What a clip had queued is dropped once it is removed, except its
            // unload handlers.
            match q {
                Queued::Block { clip, block, unload } => {
                    if unload || !host.removed(clip) {
                        let _ = self.run_block_any(host, block, clip);
                    }
                }
                Queued::Method { clip, name, args, unload } => {
                    if unload || !host.removed(clip) {
                        let o = self.clip_object(host, clip);
                        self.call_handler(host, o, name, &args);
                    }
                }
                Queued::Call { f, this, args } => {
                    self.call_top(host, f, this, &args);
                }
                Queued::Construct { clip, events } => {
                    if host.removed(clip) {
                        continue;
                    }
                    // Looked up now, not when queued: the frame's init actions,
                    // which run first, may have just registered the class.
                    let ctor = host.symbol_name(clip).and_then(|n| self.registered_class(&n, host.version_of(clip)));
                    if let Some(c) = ctor {
                        let o = self.clip_object(host, clip);
                        let pa = self.names.prototype;
                        if let Ok(Value::Object(p)) = self.get(host, c, pa) {
                            self.heap.get_mut(o).proto = Some(p);
                        }
                    }
                    for b in events {
                        let _ = self.run_block(host, b, clip);
                    }
                    if let Some(c) = ctor {
                        let o = self.clip_object(host, clip);
                        let ca = self.names.constructor_;
                        self.define_atom(o, ca, Value::Object(c), DONT_ENUM);
                        if host.version_of(clip) <= 5 {
                            let cn = self.names.constructor;
                            self.define_atom(o, cn, Value::Object(c), DONT_ENUM);
                        }
                        self.call_top(host, Value::Object(c), Value::Object(o), &[]);
                    }
                }
            }
        }
    }

    /// run_block for a clip that may have been removed (unload handlers).
    fn run_block_any(&mut self, host: &mut dyn Avm1Host, block: BlockRef, clip: DisplayId) -> Res<()> {
        if host.alive(clip) {
            return self.run_block(host, block, clip);
        }
        Ok(())
    }

    /// Pushes a script function's frame.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_call(
        &mut self,
        host: &mut dyn Avm1Host,
        sf: &Rc<ScriptFunc>,
        callee: ObjRef,
        this: Value,
        args: &[Value],
        _depth: u8,
        ret: RetMode,
        _construct: Option<ObjRef>,
    ) -> Res<()> {
        if self.frames.len() >= self.max_recursion {
            return Err(Avm1Error::RecursionLimit);
        }
        let def = sf.def.clone();
        let code = self.func_code(host, &def);
        let locals = self.alloc(None, Kind::Plain);
        let parent = sf.scope.clone().unwrap_or_else(|| self.global_scope());
        let scope = Rc::new(ScopeNode { obj: locals, kind: ScopeKind::Local, parent: Some(parent) });
        let base = sf.base.filter(|b| host.alive(*b)).or_else(|| self.clip_of(host, &this)).or_else(|| self.current_base(host));
        let mut regs = vec![Value::Undefined; if def.v2 { (def.register_count as usize).max(1) } else { 4 }];
        let version = def.version;
        self.version = version;
        let f = def.flags;
        let make_args = |avm: &mut Avm1| {
            let a = avm.new_array(args.to_vec());
            let ce = avm.names.callee;
            avm.define_atom(a, ce, Value::Object(callee), DONT_ENUM);
            let ca = avm.names.caller;
            let caller = avm.frames.last().and_then(|f| f.callee).map(Value::Object).unwrap_or(Value::Null);
            avm.define_atom(a, ca, caller, DONT_ENUM);
            Value::Object(a)
        };
        if def.v2 {
            let mut r = 1usize;
            let mut put = |regs: &mut Vec<Value>, v: Value| {
                if r < regs.len() {
                    regs[r] = v;
                }
                r += 1;
            };
            if f & compile::F2_PRELOAD_THIS != 0 {
                put(&mut regs, this.clone());
            }
            if f & compile::F2_PRELOAD_ARGUMENTS != 0 {
                let a = make_args(self);
                put(&mut regs, a);
            } else if f & compile::F2_SUPPRESS_ARGUMENTS == 0 {
                let a = make_args(self);
                let an = self.names.arguments;
                self.define_atom(locals, an, a, 0);
            }
            if f & compile::F2_PRELOAD_SUPER != 0 {
                let s = self.make_super(&this, Some(callee));
                put(&mut regs, s);
            }
            if f & compile::F2_PRELOAD_ROOT != 0 {
                let v = match base {
                    Some(b) => {
                        let r = root_of(host, b);
                        Value::Object(self.clip_object(host, r))
                    }
                    None => Value::Undefined,
                };
                put(&mut regs, v);
            }
            if f & compile::F2_PRELOAD_PARENT != 0 {
                let p = base.and_then(|b| host.parent(b));
                let v = self.clip_value(host, p);
                put(&mut regs, v);
            }
            if f & compile::F2_PRELOAD_GLOBAL != 0 {
                put(&mut regs, Value::Object(self.global));
            }
        } else {
            let a = make_args(self);
            let an = self.names.arguments;
            self.define_atom(locals, an, a, 0);
        }
        for (i, (reg, name)) in def.params.iter().enumerate() {
            let v = args.get(i).cloned().unwrap_or(Value::Undefined);
            if def.v2 && *reg != 0 {
                if (*reg as usize) < regs.len() {
                    regs[*reg as usize] = v;
                }
            } else {
                self.define_atom(locals, *name, v, 0);
            }
        }
        self.frames.push(Frame {
            code,
            pc: 0,
            scope: scope.clone(),
            orig_scope: scope,
            withs: Vec::new(),
            tries: Vec::new(),
            regs,
            this,
            base,
            target: None,
            version,
            pool: sf.def.pool.clone(),
            stack_base: self.stack.len(),
            ret,
            callee: Some(callee),
            is_frame_code: false,
        });
        Ok(())
    }

    fn current_base(&self, host: &dyn Avm1Host) -> Option<DisplayId> {
        self.frames.iter().rev().find_map(|f| f.target.or(f.base)).filter(|d| host.alive(*d))
    }

    /// `super` for a method running on `this`: the prototype above the
    /// object that holds the running function.
    pub(crate) fn make_super(&mut self, this: &Value, callee: Option<ObjRef>) -> Value {
        let Value::Object(t) = this else {
            return Value::Undefined;
        };
        let mut owner_proto = self.heap.get(*t).proto;
        if let Some(c) = callee {
            // Find the prototype holding the callee (as a method or as the
            // constructor of that prototype).
            let mut cur = self.heap.get(*t).proto;
            let ca = self.names.constructor_;
            let cn = self.names.constructor;
            for _ in 0..64 {
                let Some(p) = cur else {
                    break;
                };
                let o = self.heap.get(p);
                let holds = o.props.values().any(|pr| matches!(pr.value, Value::Object(x) if x == c));
                let is_ctor = o.props.get(&self.shapes, &self.atoms, cn, false).is_some_and(|pr| matches!(pr.value, Value::Object(x) if x == c))
                    || o.props.get(&self.shapes, &self.atoms, ca, false).is_some_and(|pr| matches!(pr.value, Value::Object(x) if x == c));
                if holds || is_ctor {
                    owner_proto = Some(p);
                    break;
                }
                cur = o.proto;
            }
        }
        let proto = owner_proto.and_then(|p| self.heap.get(p).proto);
        let s = self.alloc(None, Kind::Super { this: this.clone(), proto });
        Value::Object(s)
    }

    #[inline]
    fn pop(&mut self, fi: usize) -> Value {
        if self.stack.len() > self.frames[fi].stack_base { self.stack.pop().unwrap_or_default() } else { Value::Undefined }
    }

    #[inline]
    fn push(&mut self, v: Value) {
        self.stack.push(v);
    }

    fn pop_args(&mut self, host: &mut dyn Avm1Host, fi: usize) -> Res<Vec<Value>> {
        let n = self.pop(fi);
        let n = self.to_number(host, &n)?;
        let n = if n.is_finite() && n > 0.0 { (n as usize).min(self.stack.len().saturating_sub(self.frames[fi].stack_base)) } else { 0 };
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(self.pop(fi));
        }
        Ok(v)
    }

    /// The clip `play`/`stop`/goto act on.
    fn target_clip(&self, host: &dyn Avm1Host, fi: usize) -> Option<DisplayId> {
        let f = &self.frames[fi];
        f.target.or(f.base).filter(|d| host.alive(*d))
    }

    // ---- variables ----

    fn resolve_target_path(&mut self, host: &mut dyn Avm1Host, fi: usize, start: ObjRef, path: &str, mut first: bool) -> Res<Option<ObjRef>> {
        if path.is_empty() {
            return Ok(Some(start));
        }
        let swf5 = self.version >= 5;
        let base = self.frames[fi].base.or_else(|| self.current_base(host));
        let ci = self.ci();
        let mut p = path;
        let (mut obj, mut slash) = if let Some(rest) = p.strip_prefix('/') {
            p = rest;
            first = false;
            match base {
                Some(b) => {
                    let r = root_of(host, b);
                    (self.clip_object(host, r), true)
                }
                None => return Ok(None),
            }
        } else {
            (start, false)
        };
        while !p.is_empty() {
            if swf5 {
                p = p.trim_start_matches(':');
                if p.is_empty() {
                    break;
                }
            }
            let val = if p.starts_with("../") || p == ".." || p.starts_with("..") && (p.len() == 2 || (swf5 && p[2..].starts_with(':'))) {
                if p[2..].starts_with('/') {
                    slash = true;
                }
                p = if p.len() > 3 { &p[3..] } else { "" };
                match self.clip_id(obj).filter(|d| host.alive(*d)).and_then(|d| host.parent(d)) {
                    Some(par) => Value::Object(self.clip_object(host, par)),
                    None => return Ok(None),
                }
            } else {
                let mut pos = 0;
                let bytes = p.as_bytes();
                while pos < bytes.len() {
                    match bytes[pos] {
                        b':' if swf5 => break,
                        b'.' if swf5 && !slash => break,
                        b'/' => {
                            slash = true;
                            break;
                        }
                        _ => {}
                    }
                    pos += 1;
                }
                let name = &p[..pos];
                p = if pos < p.len() { &p[pos + 1..] } else { "" };
                let eq = |t: &str| if ci { name.eq_ignore_ascii_case(t) } else { name == t };
                if swf5 && eq("this") {
                    self.frames[fi].this.clone()
                } else if swf5 && first && eq("_root") {
                    match base {
                        Some(b) => {
                            let r = root_of(host, b);
                            Value::Object(self.clip_object(host, r))
                        }
                        None => Value::Undefined,
                    }
                } else if first && name.len() > 6 && name.as_bytes()[..6].eq_ignore_ascii_case(b"_level") {
                    let n: i32 = name[6..].parse().unwrap_or(0);
                    let l = host.level(n);
                    self.clip_value(host, l)
                } else {
                    let child = self.clip_id(obj).filter(|d| host.alive(*d)).and_then(|d| host.child_by_name(d, name, !ci));
                    match child {
                        Some(c) => Value::Object(self.clip_object(host, c)),
                        None => {
                            let a = self.atoms.intern(name);
                            self.get(host, obj, a)?
                        }
                    }
                }
            };
            first = false;
            obj = match val {
                Value::Object(o) => o,
                _ => return Ok(None),
            };
        }
        Ok(Some(obj))
    }

    /// The scope objects to try, innermost first.
    fn scope_objects(&self, fi: usize) -> Vec<(ObjRef, ScopeKind)> {
        let f = &self.frames[fi];
        let mut v: Vec<(ObjRef, ScopeKind)> = f.withs.iter().rev().filter_map(|(o, _, _)| o.map(|o| (o, ScopeKind::With))).collect();
        let mut cur = Some(&f.scope);
        while let Some(s) = cur {
            v.push((s.obj, s.kind));
            cur = s.parent.as_ref();
        }
        v
    }

    fn resolve_name(&mut self, host: &mut dyn Avm1Host, fi: usize, a: Atom) -> Res<Value> {
        let ci = self.ci();
        let key = if ci { self.atoms.fold(a) } else { a };
        if self.version >= 5 && key == self.names.this {
            return Ok(self.frames[fi].this.clone());
        }
        let is_super = key == self.names.super_;
        // Fast path: walk withs (usually empty) then scope chain without allocating a Vec.
        let with_len = self.frames[fi].withs.len();
        for wi in (0..with_len).rev() {
            if let Some(o) = self.frames[fi].withs[wi].0 {
                if let Some(v) = self.lookup_scope(host, o, a)? {
                    return Ok(v);
                }
            }
        }
        let mut cur = Some(Rc::clone(&self.frames[fi].scope));
        while let Some(s) = cur {
            if let Some(v) = self.lookup_scope(host, s.obj, a)? {
                return Ok(v);
            }
            cur = s.parent.clone();
        }
        if is_super {
            let this = self.frames[fi].this.clone();
            let callee = self.frames[fi].callee;
            return Ok(self.make_super(&this, callee));
        }
        // Path properties when no clip is on the chain.
        if self.atoms.str(a).starts_with('_') {
            let s = self.atoms.rc(a).clone();
            if let Some(b) = self.current_base(host) {
                let ob = self.clip_object(host, b);
                if let Some(v) = self.get_opt(host, ob, a, &Value::Object(ob))? {
                    if ClipProp::from_name(&s).is_none() {
                        return Ok(v);
                    }
                }
            }
        }
        Ok(Value::Undefined)
    }

    /// A scope object's own-or-inherited value, without running getters
    /// twice.
    fn lookup_scope(&mut self, host: &mut dyn Avm1Host, o: ObjRef, a: Atom) -> Res<Option<Value>> {
        let this = Value::Object(o);
        self.get_opt(host, o, a, &this)
    }

    pub(crate) fn get_variable(&mut self, host: &mut dyn Avm1Host, fi: usize, name: &str) -> Res<Value> {
        let swf5 = self.version >= 5;
        let sep = if swf5 { name.rfind([':', '.']) } else { name.rfind(':') };
        if let Some(i) = sep {
            let (path, var) = (&name[..i], &name[i + 1..]);
            if path.is_empty() {
                return Ok(Value::Undefined);
            }
            for (o, _) in self.scope_objects(fi) {
                if let Some(t) = self.resolve_target_path(host, fi, o, path, true)? {
                    let a = self.atoms.intern(var);
                    if self.has_property(host, t, a) {
                        return self.get(host, t, a);
                    }
                }
            }
            return Ok(Value::Undefined);
        }
        if swf5 && name.contains('/') {
            for (o, _) in self.scope_objects(fi) {
                if let Some(t) = self.resolve_target_path(host, fi, o, name, false)? {
                    return Ok(Value::Object(t));
                }
            }
        }
        let a = self.atoms.intern(name);
        self.resolve_name(host, fi, a)
    }

    pub(crate) fn set_variable(&mut self, host: &mut dyn Avm1Host, fi: usize, name: &str, v: Value) -> Res<()> {
        let swf5 = self.version >= 5;
        let sep = if swf5 { name.rfind([':', '.']) } else { name.rfind(':') };
        if let Some(i) = sep {
            let (path, var) = (&name[..i], &name[i + 1..]);
            if !path.is_empty() {
                for (o, _) in self.scope_objects(fi) {
                    if let Some(t) = self.resolve_target_path(host, fi, o, path, true)? {
                        let a = self.atoms.intern(var);
                        return self.set(host, t, a, v);
                    }
                }
                return Ok(());
            }
        }
        let a = self.atoms.intern(name);
        self.set_name(host, fi, a, v)
    }

    fn set_name(&mut self, host: &mut dyn Avm1Host, fi: usize, a: Atom, v: Value) -> Res<()> {
        let with_len = self.frames[fi].withs.len();
        for wi in (0..with_len).rev() {
            if let Some(o) = self.frames[fi].withs[wi].0 {
                let dead_clip = matches!(self.clip_id(o), Some(d) if !host.alive(d));
                if !dead_clip && self.has_property(host, o, a) {
                    return self.set(host, o, a, v);
                }
            }
        }
        let mut cur = Some(Rc::clone(&self.frames[fi].scope));
        while let Some(s) = cur {
            let last = s.parent.is_none();
            let o = s.obj;
            let dead_clip = matches!(self.clip_id(o), Some(d) if !host.alive(d));
            if !dead_clip && (s.kind == ScopeKind::Target || last || self.has_property(host, o, a)) {
                return self.set(host, o, a, v);
            }
            cur = s.parent.clone();
        }
        Ok(())
    }

    fn define_local(&mut self, host: &mut dyn Avm1Host, fi: usize, a: Atom, v: Value) -> Res<()> {
        let with_len = self.frames[fi].withs.len();
        for wi in (0..with_len).rev() {
            if let Some(o) = self.frames[fi].withs[wi].0 {
                if self.has_own(o, a) {
                    return self.set(host, o, a, v);
                }
            }
        }
        let mut cur = Some(Rc::clone(&self.frames[fi].scope));
        while let Some(s) = cur {
            if s.kind == ScopeKind::With {
                if self.has_own(s.obj, a) {
                    return self.set(host, s.obj, a, v);
                }
                cur = s.parent.clone();
                continue;
            }
            if s.kind == ScopeKind::Local {
                self.define_atom(s.obj, a, v, 0);
                return Ok(());
            }
            return self.set(host, s.obj, a, v);
        }
        Ok(())
    }

    fn delete_variable(&mut self, host: &mut dyn Avm1Host, fi: usize, a: Atom) -> bool {
        let with_len = self.frames[fi].withs.len();
        for wi in (0..with_len).rev() {
            if let Some(o) = self.frames[fi].withs[wi].0 {
                if self.has_property(host, o, a) {
                    return self.delete(o, a);
                }
            }
        }
        let mut cur = Some(Rc::clone(&self.frames[fi].scope));
        while let Some(s) = cur {
            if self.has_property(host, s.obj, a) {
                return self.delete(s.obj, a);
            }
            cur = s.parent.clone();
        }
        false
    }

    /// A target given as a path string or a clip object.
    fn target_from(&mut self, host: &mut dyn Avm1Host, fi: usize, v: &Value) -> Res<Option<DisplayId>> {
        match v {
            Value::Object(o) => Ok(self.clip_id(*o).filter(|d| host.alive(*d))),
            Value::Undefined => Ok(None),
            _ => {
                let s = self.to_string(host, v)?;
                let start = match self.target_clip(host, fi) {
                    Some(t) => self.clip_object(host, t),
                    None => return Ok(None),
                };
                let o = self.resolve_target_path(host, fi, start, &s, true)?;
                Ok(o.and_then(|o| self.clip_id(o)).filter(|d| host.alive(*d)))
            }
        }
    }

    /// A clip from a script value: a clip object, or a target path
    /// resolved from the running code's target (natives use this).
    pub fn target_value(&mut self, host: &mut dyn Avm1Host, v: &Value) -> Res<Option<DisplayId>> {
        if let Value::Object(o) = v {
            return Ok(self.clip_of(host, &Value::Object(*o)));
        }
        if self.frames.is_empty() {
            return Ok(None);
        }
        let fi = self.frames.len() - 1;
        self.target_from(host, fi, v)
    }

    fn make_function(&mut self, host: &mut dyn Avm1Host, fi: usize, def: &Rc<FuncDef>) -> ObjRef {
        let f = &self.frames[fi];
        let mut scope = f.scope.clone();
        // With objects are part of the captured chain.
        for (o, _, _) in &f.withs {
            if let Some(o) = o {
                scope = Rc::new(ScopeNode { obj: *o, kind: ScopeKind::With, parent: Some(scope) });
            }
        }
        let base = f.target.or(f.base);
        let sf = ScriptFunc { def: def.clone(), scope: Some(scope), base, version: def.version };
        let fp = self.protos.function;
        let fo = self.alloc(Some(fp), Kind::Function(Func::Script(Rc::new(sf))));
        let proto = self.new_object();
        let cn = self.names.constructor;
        self.define_atom(proto, cn, Value::Object(fo), DONT_ENUM);
        let pa = self.names.prototype;
        self.define_atom(fo, pa, Value::Object(proto), DONT_ENUM);
        let _ = host;
        fo
    }

    /// Starts a call from an instruction: script functions get a frame,
    /// natives run now.
    fn call_value(&mut self, host: &mut dyn Avm1Host, f: Value, this: Value, args: Vec<Value>, ret: RetMode) -> Res<Flow> {
        let Value::Object(fo) = f else {
            if ret == RetMode::Push {
                self.push(Value::Undefined);
            }
            return Ok(Flow::Next);
        };
        if let Kind::Function(Func::Script(sf)) = &self.heap.get(fo).kind {
            let sf = sf.clone();
            self.push_call(host, &sf, fo, this, &args, 0, ret, None)?;
            return Ok(Flow::Switch);
        }
        let r = self.call(host, Value::Object(fo), this, &args)?;
        if ret == RetMode::Push {
            self.push(r);
        }
        Ok(Flow::Next)
    }

    fn construct_value(&mut self, host: &mut dyn Avm1Host, ctor: Value, args: Vec<Value>) -> Res<Flow> {
        if let Value::Object(c) = ctor {
            if let Kind::Function(Func::Script(sf)) = &self.heap.get(c).kind {
                let sf = sf.clone();
                let pa = self.names.prototype;
                let proto = match self.get(host, c, pa)? {
                    Value::Object(p) => Some(p),
                    _ => Some(self.protos.object),
                };
                let this = self.alloc(proto, Kind::Plain);
                let ca = self.names.constructor_;
                self.define_atom(this, ca, ctor.clone(), DONT_ENUM);
                if self.version <= 5 {
                    let cn = self.names.constructor;
                    self.define_atom(this, cn, ctor.clone(), DONT_ENUM);
                }
                self.push_call(host, &sf, c, Value::Object(this), &args, 0, RetMode::Construct(this), Some(this))?;
                return Ok(Flow::Switch);
            }
        }
        let r = self.construct(host, &ctor, &args)?;
        self.push(r);
        Ok(Flow::Next)
    }

    /// Leaves the top frame with `v`.
    fn do_return(&mut self, v: Value) {
        let f = self.frames.pop().unwrap();
        self.stack.truncate(f.stack_base);
        match f.ret {
            RetMode::Push => self.stack.push(v),
            RetMode::Discard => {}
            RetMode::Rust => self.ret = v,
            RetMode::Construct(o) => self.stack.push(Value::Object(o)),
        }
        if let Some(top) = self.frames.last() {
            self.version = top.version;
        }
    }

    /// Unwinds a throw to the nearest handler at or above `base`.
    fn handle_throw(&mut self, base: usize, v: Value) -> Res<()> {
        loop {
            if self.frames.len() <= base {
                return Err(Avm1Error::Thrown(v));
            }
            let fi = self.frames.len() - 1;
            while let Some(h) = self.frames[fi].tries.last_mut() {
                let target = match h.state {
                    TryState::Try if h.info.has_catch => {
                        h.state = TryState::Catch;
                        Some((h.info.try_end, true))
                    }
                    TryState::Try | TryState::Catch if h.info.has_finally => {
                        h.state = TryState::Finally;
                        h.pending = Some(v.clone());
                        Some((h.info.catch_end, false))
                    }
                    _ => None,
                };
                match target {
                    Some((off, catch)) => {
                        let (sl, wl) = (h.stack_len, h.withs);
                        let info = h.info.clone();
                        self.stack.truncate(sl);
                        self.frames[fi].withs.truncate(wl);
                        if catch {
                            match &info.var {
                                CatchTarget::Register(r) => {
                                    if let Some(x) = self.frames[fi].regs.get_mut(*r as usize) {
                                        *x = v.clone();
                                    }
                                }
                                CatchTarget::Name(a) => {
                                    // Defined on the local scope.
                                    let o = self.frames[fi].scope.obj;
                                    self.define_atom(o, *a, v.clone(), 0);
                                }
                            }
                        }
                        let code = self.frames[fi].code.clone();
                        self.frames[fi].pc = index_at(&code, off);
                        return Ok(());
                    }
                    None => {
                        self.frames[fi].tries.pop();
                    }
                }
            }
            let f = self.frames.pop().unwrap();
            self.stack.truncate(f.stack_base);
        }
    }

    /// Runs frames until the stack is back to `base` frames.
    pub(crate) fn run(&mut self, host: &mut dyn Avm1Host, base: usize) -> Res<()> {
        let mut count: u32 = 0;
        'outer: loop {
            if self.frames.len() <= base {
                return Ok(());
            }
            let fi = self.frames.len() - 1;
            let code = self.frames[fi].code.clone();
            self.version = self.frames[fi].version;
            loop {
                count += 1;
                if count >= CHECK_EVERY {
                    count = 0;
                    // A runaway loop can also fill memory first.
                    if host.wall_ms() > self.deadline || self.stack.len() > MAX_STACK {
                        return Err(Avm1Error::Timeout);
                    }
                }
                let pc = self.frames[fi].pc;
                let Some(ins) = code.instrs.get(pc) else {
                    self.do_return(Value::Undefined);
                    continue 'outer;
                };
                self.frames[fi].pc = pc + 1;
                match self.step(host, fi, &code, ins) {
                    Ok(Flow::Next) => {}
                    Ok(Flow::Switch) => continue 'outer,
                    Err(Avm1Error::Thrown(v)) => {
                        self.handle_throw(base, v)?;
                        continue 'outer;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    }

    fn after_call(&mut self, host: &dyn Avm1Host, fi: usize) -> Flow {
        // Frame code stops once its clip is gone.
        if fi < self.frames.len() && self.frames[fi].is_frame_code {
            if let Some(b) = self.frames[fi].base {
                if !host.alive(b) {
                    self.do_return(Value::Undefined);
                    return Flow::Switch;
                }
            }
        }
        Flow::Next
    }

    fn jump(&mut self, fi: usize, code: &Code, to: u32) {
        let f = &mut self.frames[fi];
        f.pc = to as usize;
        if f.withs.is_empty() && f.tries.is_empty() {
            return;
        }
        let off = code.offsets.get(to as usize).copied().unwrap_or(u32::MAX);
        while let Some((_, s, e)) = f.withs.last() {
            if off < *s || off >= *e {
                f.withs.pop();
            } else {
                break;
            }
        }
        while let Some(h) = f.tries.last() {
            if off < h.info.start || off >= h.info.finally_end {
                f.tries.pop();
            } else {
                break;
            }
        }
    }

    fn step(&mut self, host: &mut dyn Avm1Host, fi: usize, code: &Rc<Code>, ins: &Instr) -> Res<Flow> {
        use Instr as I;
        let v = self.version;
        match ins {
            I::Push(x) => self.push(x.clone()),
            I::PushReg(r) => {
                let x = self.frames[fi].regs.get(*r as usize).cloned().unwrap_or_default();
                self.push(x);
            }
            I::Pop => {
                self.pop(fi);
            }
            I::Dup => {
                let x = self.pop(fi);
                self.push(x.clone());
                self.push(x);
            }
            I::Swap => {
                let a = self.pop(fi);
                let b = self.pop(fi);
                self.push(a);
                self.push(b);
            }
            I::StoreReg(r) => {
                let x = if self.stack.len() > self.frames[fi].stack_base { self.stack.last().cloned().unwrap_or_default() } else { Value::Undefined };
                if let Some(slot) = self.frames[fi].regs.get_mut(*r as usize) {
                    *slot = x;
                }
            }
            I::Add => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let r = self.to_number(host, &a)? + self.to_number(host, &b)?;
                self.push(Value::Number(r));
            }
            I::Add2 => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let r = match (&a, &b) {
                    (Value::Number(x), Value::Number(y)) => Value::Number(x + y),
                    _ => {
                        let pa = self.to_primitive(host, &a)?;
                        let pb = self.to_primitive(host, &b)?;
                        if matches!(pa, Value::String(_)) || matches!(pb, Value::String(_)) {
                            let sa = self.to_string(host, &pa)?;
                            let sb = self.to_string(host, &pb)?;
                            let mut s = String::with_capacity(sa.len() + sb.len());
                            s.push_str(&sa);
                            s.push_str(&sb);
                            Value::String(Rc::from(s))
                        } else {
                            Value::Number(self.to_number(host, &pa)? + self.to_number(host, &pb)?)
                        }
                    }
                };
                self.push(r);
            }
            I::Sub | I::Mul | I::Div | I::Mod => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let x = self.to_number(host, &a)?;
                let y = self.to_number(host, &b)?;
                let r = match ins {
                    I::Sub => Value::Number(x - y),
                    I::Mul => Value::Number(x * y),
                    I::Div => {
                        if y == 0.0 && v < 5 {
                            Value::str("#ERROR#")
                        } else {
                            Value::Number(x / y)
                        }
                    }
                    _ => Value::Number(x % y),
                };
                self.push(r);
            }
            I::Equals | I::Less => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let x = self.to_number(host, &a)?;
                let y = self.to_number(host, &b)?;
                let r = if matches!(ins, I::Equals) { x == y } else { x < y };
                self.push(if v >= 5 { Value::Bool(r) } else { Value::Number(r as u8 as f64) });
            }
            I::Equals2 => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let r = self.loose_eq(host, &a, &b)?;
                self.push(Value::Bool(r));
            }
            I::StrictEquals => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                self.push(Value::Bool(a.strict_eq(&b)));
            }
            I::Less2 => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let r = self.less(host, &a, &b)?;
                self.push(r);
            }
            I::Greater => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let r = self.less(host, &b, &a)?;
                self.push(r);
            }
            I::And | I::Or => {
                let b = self.pop(fi).as_bool(v);
                let a = self.pop(fi).as_bool(v);
                let r = if matches!(ins, I::And) { a && b } else { a || b };
                self.push(if v >= 5 { Value::Bool(r) } else { Value::Number(r as u8 as f64) });
            }
            I::Not => {
                let a = self.pop(fi).as_bool(v);
                self.push(if v >= 5 { Value::Bool(!a) } else { Value::Number((!a) as u8 as f64) });
            }
            I::StrEquals | I::StrLess | I::StrGreater => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let sa = self.to_string(host, &a)?;
                let sb = self.to_string(host, &b)?;
                let r = match ins {
                    I::StrEquals => sa == sb,
                    I::StrLess => sa < sb,
                    _ => sa > sb,
                };
                self.push(if v >= 5 { Value::Bool(r) } else { Value::Number(r as u8 as f64) });
            }
            I::StrLength | I::MbStrLength => {
                let a = self.pop(fi);
                let s = self.to_string(host, &a)?;
                self.push(Value::Number(s.chars().count() as f64));
            }
            I::StrExtract | I::MbStrExtract => {
                let count = self.pop(fi);
                let index = self.pop(fi);
                let s = self.pop(fi);
                let s = self.to_string(host, &s)?;
                let count = to_i32(self.to_number(host, &count)?);
                let index = to_i32(self.to_number(host, &index)?).max(1) - 1;
                let chars: Vec<char> = s.chars().collect();
                let start = (index as usize).min(chars.len());
                let end = if count < 0 { chars.len() } else { (start + count as usize).min(chars.len()) };
                let r: String = chars[start..end].iter().collect();
                self.push(Value::from(r));
            }
            I::StrAdd => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let sa = self.to_string(host, &a)?;
                let sb = self.to_string(host, &b)?;
                self.push(Value::from(format!("{sa}{sb}")));
            }
            I::CharToAscii => {
                let a = self.pop(fi);
                let s = self.to_string(host, &a)?;
                let r = s.encode_utf16().next().map(|c| c as f64).unwrap_or(0.0);
                self.push(Value::Number(r));
            }
            I::AsciiToChar => {
                let a = self.pop(fi);
                let n = to_u32(self.to_number(host, &a)?) as u16;
                let s = if n == 0 { String::new() } else { String::from_utf16_lossy(&[n]) };
                self.push(Value::from(s));
            }
            I::ToInteger => {
                let a = self.pop(fi);
                let n = self.to_number(host, &a)?;
                self.push(Value::Number(if v < 5 && n.is_nan() { 0.0 } else { to_i32(n) as f64 }));
            }
            I::ToNumber => {
                let a = self.pop(fi);
                let n = self.to_number(host, &a)?;
                self.push(Value::Number(n));
            }
            I::ToString => {
                let a = self.pop(fi);
                let s = self.to_string(host, &a)?;
                self.push(Value::String(s));
            }
            I::BitAnd | I::BitOr | I::BitXor | I::Shl | I::Shr | I::Ushr => {
                let b = self.pop(fi);
                let a = self.pop(fi);
                let x = to_i32(self.to_number(host, &a)?);
                let y = to_i32(self.to_number(host, &b)?);
                let r = match ins {
                    I::BitAnd => (x & y) as f64,
                    I::BitOr => (x | y) as f64,
                    I::BitXor => (x ^ y) as f64,
                    I::Shl => x.wrapping_shl(y as u32 & 31) as f64,
                    I::Shr => x.wrapping_shr(y as u32 & 31) as f64,
                    _ => ((x as u32) >> (y as u32 & 31)) as f64,
                };
                self.push(Value::Number(r));
            }
            I::Inc | I::Dec => {
                let a = self.pop(fi);
                let n = self.to_number(host, &a)?;
                self.push(Value::Number(if matches!(ins, I::Inc) { n + 1.0 } else { n - 1.0 }));
            }
            I::TypeOf => {
                let a = self.pop(fi);
                let t = self.type_of(&a);
                self.push(Value::str(t));
            }
            I::InstanceOf => {
                let c = self.pop(fi);
                let o = self.pop(fi);
                let r = self.instance_of(host, &o, &c)?;
                self.push(Value::Bool(r));
            }
            I::CastOp => {
                let o = self.pop(fi);
                let c = self.pop(fi);
                let r = if self.instance_of(host, &o, &c)? { o } else { Value::Null };
                self.push(r);
            }
            I::ImplementsOp => {
                let c = self.pop(fi);
                let ifaces = self.pop_args(host, fi)?;
                if let Value::Object(c) = c {
                    let pa = self.names.prototype;
                    if let Value::Object(p) = self.get(host, c, pa)? {
                        let list: Vec<ObjRef> = ifaces.iter().filter_map(|i| i.as_object()).collect();
                        self.heap.get_mut(p).interfaces = list;
                    }
                }
            }
            I::Extends => {
                let sup = self.pop(fi);
                let sub = self.pop(fi);
                if let (Value::Object(sub), Value::Object(sup)) = (sub, sup) {
                    let pa = self.names.prototype;
                    let sp = self.get(host, sup, pa)?.as_object();
                    let p = self.alloc(sp, Kind::Plain);
                    let ca = self.names.constructor_;
                    self.define_atom(p, ca, Value::Object(sup), DONT_ENUM);
                    if v <= 5 {
                        let cn = self.names.constructor;
                        self.define_atom(p, cn, Value::Object(sup), DONT_ENUM);
                    }
                    self.define_atom(sub, pa, Value::Object(p), DONT_ENUM);
                }
            }
            I::GetVar => {
                let n = self.pop(fi);
                let s = self.to_string(host, &n)?;
                let r = self.get_variable(host, fi, &s)?;
                self.push(r);
            }
            I::GetVarK(a) => {
                let simple = !self.atoms.str(*a).as_bytes().iter().any(|&b| b == b':' || b == b'.' || b == b'/');
                let r = if simple {
                    self.resolve_name(host, fi, *a)?
                } else {
                    let s = self.atoms.rc(*a).clone();
                    self.get_variable(host, fi, &s)?
                };
                self.push(r);
            }
            I::SetVar => {
                let x = self.pop(fi);
                let n = self.pop(fi);
                let s = self.to_string(host, &n)?;
                self.set_variable(host, fi, &s, x)?;
            }
            I::DefineLocal => {
                let x = self.pop(fi);
                let n = self.pop(fi);
                let s = self.to_string(host, &n)?;
                let a = self.atoms.intern(&s);
                self.define_local(host, fi, a, x)?;
            }
            I::DefineLocal2 => {
                let n = self.pop(fi);
                let s = self.to_string(host, &n)?;
                let a = self.atoms.intern(&s);
                let local = self.frames[fi].scope.obj;
                if !self.has_own(local, a) {
                    self.define_local(host, fi, a, Value::Undefined)?;
                }
            }
            I::Delete => {
                let n = self.pop(fi);
                let o = self.pop(fi);
                let s = self.to_string(host, &n)?;
                let a = self.atoms.intern(&s);
                let r = match o {
                    Value::Object(o) => self.delete(o, a),
                    _ => false,
                };
                self.push(Value::Bool(r));
            }
            I::Delete2 => {
                let n = self.pop(fi);
                let s = self.to_string(host, &n)?;
                let a = self.atoms.intern(&s);
                let r = self.delete_variable(host, fi, a);
                self.push(Value::Bool(r));
            }
            I::GetMember => {
                let n = self.pop(fi);
                let o = self.pop(fi);
                if let (Value::Number(i), Value::Object(obj)) = (&n, &o) {
                    if let Kind::Array(arr) = &self.heap.get(*obj).kind {
                        if *i >= 0.0 && i.fract() == 0.0 && (*i as usize) < arr.len() {
                            let x = arr[*i as usize].clone();
                            self.push(x);
                            return Ok(Flow::Next);
                        }
                    }
                }
                let s = self.to_string(host, &n)?;
                let a = self.atoms.intern(&s);
                let r = self.get_member(host, &o, a)?;
                self.push(r);
            }
            I::GetMemberK(a, ic) => {
                let o = self.pop(fi);
                if let Value::Object(obj) = &o {
                    let ob = self.heap.get(*obj);
                    let cache = code.ics[*ic as usize].get();
                    if let Some(sh) = ob.props.shape() {
                        if cache.0 == sh.0 + 1 && cache.2 == a.0 {
                            if let Some(p) = ob.props.slot(cache.1) {
                                if p.accessor.is_none() {
                                    let x = p.value.clone();
                                    self.push(x);
                                    return Ok(Flow::Next);
                                }
                            }
                        }
                        if let Some(slot) = ob.props.find(&self.shapes, &self.atoms, *a, v <= 6) {
                            if ob.props.slot(slot).is_some_and(|p| p.accessor.is_none()) {
                                code.ics[*ic as usize].set((sh.0 + 1, slot, a.0));
                            }
                        }
                    }
                }
                let r = self.get_member(host, &o, *a)?;
                self.push(r);
            }
            I::SetMember(ic) => {
                let x = self.pop(fi);
                let n = self.pop(fi);
                let o = self.pop(fi);
                let Value::Object(obj) = o else {
                    return Ok(Flow::Next);
                };
                if let (Value::Number(i), Kind::Array(_)) = (&n, &self.heap.get(obj).kind) {
                    if *i >= 0.0 && i.fract() == 0.0 && *i < crate::ops::MAX_ARRAY as f64 {
                        let i = *i as usize;
                        if let Kind::Array(arr) = &mut self.heap.get_mut(obj).kind {
                            if i >= arr.len() {
                                arr.resize(i + 1, Value::Undefined);
                            }
                            arr[i] = x;
                        }
                        return Ok(Flow::Next);
                    }
                }
                let s = self.to_string(host, &n)?;
                let a = self.atoms.intern(&s);
                // Inline cache: an existing plain own property.
                let ob = self.heap.get_mut(obj);
                if (*ic as usize) < code.ics.len() && ob.watchers.is_empty() && matches!(ob.kind, Kind::Plain | Kind::Clip(_)) {
                    if let Some(sh) = ob.props.shape() {
                        let cache = code.ics[*ic as usize].get();
                        if cache.0 == sh.0 + 1 && cache.2 == a.0 {
                            if let Some(p) = ob.props.slot_mut(cache.1) {
                                if p.accessor.is_none() && p.flags & crate::object::READ_ONLY == 0 {
                                    p.value = x;
                                    return Ok(Flow::Next);
                                }
                            }
                        }
                    }
                }
                self.set(host, obj, a, x)?;
                let ob = self.heap.get(obj);
                if (*ic as usize) < code.ics.len() && matches!(ob.kind, Kind::Plain | Kind::Clip(_)) {
                    if let Some(sh) = ob.props.shape() {
                        if let Some(slot) = ob.props.find(&self.shapes, &self.atoms, a, v <= 6) {
                            if ob.props.slot(slot).is_some_and(|p| p.accessor.is_none()) {
                                code.ics[*ic as usize].set((sh.0 + 1, slot, a.0));
                            }
                        }
                    }
                }
            }
            I::GetProperty => {
                let idx = self.pop(fi);
                let t = self.pop(fi);
                let idx = self.to_number(host, &idx)?;
                let target = self.target_from(host, fi, &t)?;
                let r = match (target, ClipProp::from_index(idx)) {
                    (Some(d), Some(p)) => host.get_clip_prop(d, p),
                    _ => Value::Undefined,
                };
                self.push(r);
            }
            I::SetProperty => {
                let x = self.pop(fi);
                let idx = self.pop(fi);
                let t = self.pop(fi);
                let idx = self.to_number(host, &idx)?;
                let target = self.target_from(host, fi, &t)?;
                if let (Some(d), Some(p)) = (target, ClipProp::from_index(idx)) {
                    self.set_clip_prop(host, d, p, &x)?;
                }
            }
            I::CallFunction => {
                let n = self.pop(fi);
                let args = self.pop_args(host, fi)?;
                let s = self.to_string(host, &n)?;
                let f = self.get_variable(host, fi, &s)?;
                let this = match self.target_clip(host, fi) {
                    Some(t) => Value::Object(self.clip_object(host, t)),
                    None => Value::Undefined,
                };
                let flow = self.call_value(host, f, this, args, RetMode::Push)?;
                if let Flow::Next = flow {
                    return Ok(self.after_call(host, fi));
                }
                return Ok(flow);
            }
            I::CallMethod | I::CallMethodK(_) => {
                let name = match ins {
                    I::CallMethodK(a) => Value::String(self.atoms.rc(*a).clone()),
                    _ => self.pop(fi),
                };
                let o = self.pop(fi);
                let args = self.pop_args(host, fi)?;
                if o.is_nullish() {
                    self.push(Value::Undefined);
                    return Ok(Flow::Next);
                }
                let empty = match &name {
                    Value::Undefined => true,
                    Value::String(s) => s.is_empty(),
                    _ => false,
                };
                let flow = if empty {
                    self.call_value(host, o, Value::Undefined, args, RetMode::Push)?
                } else {
                    let a = match ins {
                        I::CallMethodK(a) => *a,
                        _ => {
                            let s = self.to_string(host, &name)?;
                            self.atoms.intern(&s)
                        }
                    };
                    let f = self.get_member(host, &o, a)?;
                    let this = match &o {
                        Value::Object(ob) => match &self.heap.get(*ob).kind {
                            Kind::Super { this, .. } => this.clone(),
                            _ => o.clone(),
                        },
                        _ => o.clone(),
                    };
                    self.call_value(host, f, this, args, RetMode::Push)?
                };
                if let Flow::Next = flow {
                    return Ok(self.after_call(host, fi));
                }
                return Ok(flow);
            }
            I::NewObject => {
                let n = self.pop(fi);
                let args = self.pop_args(host, fi)?;
                let s = self.to_string(host, &n)?;
                let c = self.get_variable(host, fi, &s)?;
                return self.construct_value(host, c, args);
            }
            I::NewMethod => {
                let n = self.pop(fi);
                let o = self.pop(fi);
                let args = self.pop_args(host, fi)?;
                let empty = match &n {
                    Value::Undefined => true,
                    Value::String(s) => s.is_empty(),
                    _ => false,
                };
                let c = if empty {
                    o
                } else {
                    let s = self.to_string(host, &n)?;
                    let a = self.atoms.intern(&s);
                    self.get_member(host, &o, a)?
                };
                return self.construct_value(host, c, args);
            }
            I::Return => {
                let x = self.pop(fi);
                self.do_return(x);
                return Ok(Flow::Switch);
            }
            I::End => {
                self.do_return(Value::Undefined);
                return Ok(Flow::Switch);
            }
            I::InitArray => {
                let items = self.pop_args(host, fi)?;
                let a = self.new_array(items);
                self.push(Value::Object(a));
            }
            I::InitObject => {
                let n = self.pop(fi);
                let n = self.to_number(host, &n)?;
                let n = if n.is_finite() && n > 0.0 { n as usize } else { 0 };
                let o = self.new_object();
                for _ in 0..n {
                    let x = self.pop(fi);
                    let k = self.pop(fi);
                    let s = self.to_string(host, &k)?;
                    let a = self.atoms.intern(&s);
                    self.set(host, o, a, x)?;
                }
                self.push(Value::Object(o));
            }
            I::Enumerate | I::Enumerate2 => {
                let x = self.pop(fi);
                let obj = if matches!(ins, I::Enumerate) {
                    let s = self.to_string(host, &x)?;
                    self.get_variable(host, fi, &s)?
                } else {
                    x
                };
                self.push(Value::Null);
                if let Value::Object(o) = obj {
                    let keys = self.keys(host, o);
                    for k in keys {
                        self.push(Value::String(k));
                    }
                }
            }
            I::DefineFunction(def) => {
                let own;
                let def = if def.dynamic_pool {
                    own = Rc::new(FuncDef {
                        name: def.name.clone(),
                        params: def.params.clone(),
                        pool: self.frames[fi].pool.clone(),
                        code: OnceCell::new(),
                        ..**def
                    });
                    &own
                } else {
                    def
                };
                let fo = self.make_function(host, fi, def);
                if def.name.is_empty() {
                    self.push(Value::Object(fo));
                } else {
                    let a = self.atoms.intern(&def.name);
                    self.define_local(host, fi, a, Value::Object(fo))?;
                }
            }
            I::Jump(t) => self.jump(fi, code, *t),
            I::If(t) => {
                let c = self.pop(fi);
                if c.as_bool(v) {
                    self.jump(fi, code, *t);
                }
            }
            I::With { start, end } => {
                let o = self.pop(fi);
                let o = self.to_object(&o);
                self.frames[fi].withs.push((o, *start, *end));
            }
            I::WithEnd(end) => {
                let f = &mut self.frames[fi];
                if f.withs.last().is_some_and(|(_, _, e)| e == end) {
                    f.withs.pop();
                }
            }
            I::Try(info) => {
                let h = Handler {
                    info: info.clone(),
                    state: TryState::Try,
                    pending: None,
                    stack_len: self.stack.len(),
                    withs: self.frames[fi].withs.len(),
                };
                self.frames[fi].tries.push(h);
            }
            I::TryMark(start, mark) => {
                let f = &mut self.frames[fi];
                let Some(h) = f.tries.last_mut().filter(|h| h.info.start == *start) else {
                    return Ok(Flow::Next);
                };
                match (mark, h.state) {
                    (TryMark::TryEnd, TryState::Try) => {
                        if h.info.has_finally {
                            h.state = TryState::Finally;
                            let off = h.info.catch_end;
                            f.pc = index_at(code, off);
                        } else {
                            let off = h.info.finally_end;
                            f.tries.pop();
                            f.pc = index_at(code, off);
                        }
                    }
                    (TryMark::CatchEnd, TryState::Catch) => {
                        if h.info.has_finally {
                            h.state = TryState::Finally;
                        } else {
                            f.tries.pop();
                        }
                    }
                    (TryMark::FinallyEnd, TryState::Finally) => {
                        let pending = h.pending.take();
                        f.tries.pop();
                        if let Some(p) = pending {
                            return Err(Avm1Error::Thrown(p));
                        }
                    }
                    _ => {}
                }
            }
            I::Throw => {
                let x = self.pop(fi);
                return Err(Avm1Error::Thrown(x));
            }
            I::GotoFrame(f) => {
                if let Some(t) = self.target_clip(host, fi) {
                    host.goto(t, FrameRef::Number(*f as u32 + 1), false);
                }
            }
            I::GotoLabel(l) => {
                if let Some(t) = self.target_clip(host, fi) {
                    host.goto(t, FrameRef::Label(l.to_string()), false);
                }
            }
            I::GotoFrame2 { play, bias } => {
                let fr = self.pop(fi);
                let mut target = self.target_clip(host, fi);
                let fref = match &fr {
                    Value::String(s) => {
                        let (path, frame) = match s.rfind(':') {
                            Some(i) => (Some(&s[..i]), &s[i + 1..]),
                            None => (None, &s[..]),
                        };
                        if let Some(p) = path {
                            target = self.target_from(host, fi, &Value::str(p))?;
                        }
                        match frame.parse::<f64>() {
                            Ok(n) => FrameRef::Number((n as i64 + *bias as i64).max(0) as u32),
                            Err(_) => FrameRef::Label(frame.to_string()),
                        }
                    }
                    _ => {
                        let n = self.to_number(host, &fr)?;
                        FrameRef::Number((to_i32(n) as i64 + *bias as i64).max(0) as u32)
                    }
                };
                if let Some(t) = target {
                    host.goto(t, fref, *play);
                }
            }
            I::NextFrame | I::PrevFrame => {
                if let Some(t) = self.target_clip(host, fi) {
                    host.step_frame(t, if matches!(ins, I::NextFrame) { 1 } else { -1 });
                }
            }
            I::Play | I::Stop => {
                if let Some(t) = self.target_clip(host, fi) {
                    host.set_playing(t, matches!(ins, I::Play));
                }
            }
            I::ToggleQuality => {
                let q = host.quality();
                host.set_quality(if q == "LOW" { "HIGH" } else { "LOW" });
            }
            I::StopSounds => {
                host.stop_all_sounds();
                self.sounds.clear();
            }
            I::SetTarget(path) => {
                let p = path.clone();
                self.set_target(host, fi, Value::String(p))?;
            }
            I::SetTarget2 => {
                let t = self.pop(fi);
                self.set_target(host, fi, t)?;
            }
            I::GetUrl { url, target } => {
                let (u, t) = (url.to_string(), target.to_string());
                self.get_url(host, fi, &u, &t, 0)?;
            }
            I::GetUrl2(flags) => {
                let t = self.pop(fi);
                let u = self.pop(fi);
                let u = self.to_string(host, &u)?;
                let t2 = self.to_string(host, &t)?;
                if flags & 0xC0 != 0 {
                    // Load into a clip: the target may be a clip object.
                    let clip = self.target_from(host, fi, &t)?;
                    let method = match flags & 3 {
                        1 => "GET",
                        2 => "POST",
                        _ => "",
                    };
                    if let Some(lv) = t2.strip_prefix("_level").and_then(|n| n.parse::<i32>().ok()) {
                        if flags & 0x80 != 0 {
                            if let Some(l) = host.level(lv) {
                                host.load_url(&u, method, None, LoadKind::Variables(l));
                            }
                        } else {
                            host.load_url(&u, method, None, LoadKind::Movie { target: LoadTarget::Level(lv), loader: None });
                        }
                    } else if let Some(c) = clip {
                        if flags & 0x80 != 0 {
                            host.load_url(&u, method, None, LoadKind::Variables(c));
                        } else {
                            host.load_url(&u, method, None, LoadKind::Movie { target: LoadTarget::Clip(c), loader: None });
                        }
                    }
                } else {
                    self.get_url(host, fi, &u, &t2, *flags)?;
                }
            }
            I::WaitForFrame { frame, skip_to } => {
                if let Some(t) = self.target_clip(host, fi) {
                    if !host.frame_loaded(t, FrameRef::Number(*frame as u32 + 1)) {
                        self.jump(fi, code, *skip_to);
                    }
                }
            }
            I::WaitForFrame2 { skip_to } => {
                let fr = self.pop(fi);
                if let Some(t) = self.target_clip(host, fi) {
                    let fref = match &fr {
                        Value::String(s) => FrameRef::Label(s.to_string()),
                        _ => FrameRef::Number(to_i32(self.to_number(host, &fr)?).max(0) as u32),
                    };
                    if !host.frame_loaded(t, fref) {
                        self.jump(fi, code, *skip_to);
                    }
                }
            }
            I::CloneSprite => {
                let depth = self.pop(fi);
                let name = self.pop(fi);
                let src = self.pop(fi);
                // CloneSprite's depth is unbiased (the compiler adds 16384);
                // the method form and the host take script depths.
                let depth = self.to_i32(host, &depth)?;
                let name = self.to_string(host, &name)?;
                if (0..=2_130_706_428).contains(&depth) {
                    if let Some(s) = self.target_from(host, fi, &src)? {
                        host.duplicate(s, &name, depth - 16384);
                    }
                }
            }
            I::RemoveSprite => {
                let t = self.pop(fi);
                if let Some(d) = self.target_from(host, fi, &t)? {
                    if host.depth(d) >= 0 {
                        host.remove_clip(d);
                    }
                }
            }
            I::StartDrag => {
                let t = self.pop(fi);
                let lock = self.pop(fi).as_bool(v);
                let constrain = self.pop(fi).as_bool(v);
                let rect = if constrain {
                    let y2 = self.pop(fi);
                    let x2 = self.pop(fi);
                    let y1 = self.pop(fi);
                    let x1 = self.pop(fi);
                    Some((self.to_number(host, &x1)?, self.to_number(host, &y1)?, self.to_number(host, &x2)?, self.to_number(host, &y2)?))
                } else {
                    None
                };
                if let Some(d) = self.target_from(host, fi, &t)? {
                    host.start_drag(d, lock, rect);
                }
            }
            I::EndDrag => host.stop_drag(),
            I::Trace => {
                let x = self.pop(fi);
                let s = match &x {
                    Value::Undefined => Rc::from("undefined"),
                    _ => self.to_string(host, &x)?,
                };
                host.trace(&s);
            }
            I::GetTime => {
                let t = host.now_ms();
                self.push(Value::Number(t.floor()));
            }
            I::Random => {
                let m = self.pop(fi);
                let m = self.to_number(host, &m)?;
                let r = host.random_int(m as i32) as f64;
                self.push(Value::Number(r));
            }
            I::TargetPath => {
                let x = self.pop(fi);
                let r = match self.clip_of(host, &x) {
                    Some(d) => Value::from(host.path(d)),
                    None => Value::Undefined,
                };
                self.push(r);
            }
            I::FsCommand2 => {
                let _ = self.pop_args(host, fi)?;
                self.push(Value::Number(0.0));
            }
            I::Call => {
                let fr = self.pop(fi);
                let mut target = self.target_clip(host, fi);
                let fref = match &fr {
                    Value::String(s) => {
                        let (path, frame) = match s.rfind(':') {
                            Some(i) => (Some(&s[..i]), &s[i + 1..]),
                            None => (None, &s[..]),
                        };
                        if let Some(p) = path {
                            target = self.target_from(host, fi, &Value::str(p))?;
                        }
                        match frame.parse::<f64>() {
                            Ok(n) => FrameRef::Number(n.max(0.0) as u32),
                            Err(_) => FrameRef::Label(frame.to_string()),
                        }
                    }
                    _ => FrameRef::Number(to_i32(self.to_number(host, &fr)?).max(0) as u32),
                };
                if let Some(t) = target {
                    for b in host.frame_actions(t, fref) {
                        self.run_block(host, b, t)?;
                    }
                }
            }
            I::PushConst(i) => {
                let c = self.frames[fi].pool.get(*i as usize).map_or(Value::Undefined, |s| Value::String(s.clone()));
                self.push(c);
            }
            I::SetPool(p) => {
                self.frames[fi].pool = p.clone();
                self.last_pool = p.clone();
            }
            I::Nop => {}
        }
        Ok(Flow::Next)
    }

    fn set_target(&mut self, host: &mut dyn Avm1Host, fi: usize, t: Value) -> Res<()> {
        let empty = match &t {
            Value::String(s) => s.is_empty(),
            Value::Undefined => true,
            _ => false,
        };
        if empty {
            let f = &mut self.frames[fi];
            f.target = None;
            f.scope = f.orig_scope.clone();
            return Ok(());
        }
        // Paths resolve from the base clip.
        let base = self.frames[fi].base;
        let target = match &t {
            Value::Object(o) => self.clip_id(*o).filter(|d| host.alive(*d)),
            _ => {
                let s = self.to_string(host, &t)?;
                match base.filter(|b| host.alive(*b)) {
                    Some(b) => {
                        let start = self.clip_object(host, b);
                        let o = self.resolve_target_path(host, fi, start, &s, true)?;
                        o.and_then(|o| self.clip_id(o)).filter(|d| host.alive(*d))
                    }
                    None => None,
                }
            }
        };
        match target {
            Some(d) => {
                let obj = self.clip_object(host, d);
                let f = &mut self.frames[fi];
                f.target = Some(d);
                f.scope = Rc::new(ScopeNode { obj, kind: ScopeKind::Target, parent: Some(f.orig_scope.clone()) });
            }
            None => {
                // An unknown target: clip actions do nothing until reset.
                let f = &mut self.frames[fi];
                f.target = Some(u64::MAX);
            }
        }
        Ok(())
    }

    fn get_url(&mut self, host: &mut dyn Avm1Host, fi: usize, url: &str, target: &str, flags: u8) -> Res<()> {
        let _ = fi;
        if let Some(cmd) = url.strip_prefix("FSCommand:").or_else(|| url.strip_prefix("fscommand:")) {
            host.fscommand(cmd, target);
            return Ok(());
        }
        if let Some(n) = target.strip_prefix("_level").and_then(|n| n.parse::<i32>().ok()) {
            if url.is_empty() {
                host.unload_movie(LoadTarget::Level(n));
            } else {
                let method = match flags & 3 {
                    1 => "GET",
                    2 => "POST",
                    _ => "",
                };
                host.load_url(url, method, None, LoadKind::Movie { target: LoadTarget::Level(n), loader: None });
            }
            return Ok(());
        }
        host.navigate(url, target);
        Ok(())
    }
}

/// The instruction index for a byte offset (the first one there).
fn index_at(code: &Code, off: u32) -> usize {
    code.offsets.iter().position(|o| *o == off).unwrap_or(code.instrs.len().saturating_sub(1))
}

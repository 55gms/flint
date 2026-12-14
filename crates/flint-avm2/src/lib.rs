//! Flint's ActionScript 3 virtual machine: ABC linking, a verifier that
//! compiles methods to a typed register IR, the interpreter, and the
//! classes that need no display list. `flint-core` supplies the rest as
//! further native packs and reaches its player through `Host`.

pub mod builtins;
pub mod bytes;
pub mod domain;
pub mod interp;
pub mod ir;
pub mod link;
pub mod lower;
pub mod names;
pub mod natives;
pub mod object;
pub mod props;
pub mod strs;
pub mod table;
pub mod value;
pub mod verify;

use std::any::Any;
use std::rc::Rc;

pub use flint_heap::{Heap, ObjRef, Trace};

use domain::{Domain, DomainId};
use link::{RunState, Script};
use names::{Atom, FxMap, Names, PUBLIC, QName};
pub use natives::{NativeFn, Pack};
pub use object::{ClassDef, ClassId, Func, Method, MethodId, NativeData, Object, Scope, Ty};
pub use strs::AvmStr;
pub use value::Value;

#[derive(Debug, Clone)]
pub enum Avm2Error {
    /// An AS3 exception.
    Thrown(Value),
    /// The script ran past its time limit.
    Timeout,
    /// Calls nested too deeply for natives to unwind by exception.
    RecursionLimit,
}

pub type Res<T> = Result<T, Avm2Error>;

/// What the VM needs from the player around it. The natives in
/// `flint-core` get the player itself through `as_any`.
pub trait Host {
    fn trace(&mut self, s: &str);
    /// Milliseconds since the movie started (`getTimer`).
    fn now_ms(&mut self) -> f64;
    /// The wall clock: milliseconds since 1970, UTC.
    fn date_ms(&mut self) -> f64;
    /// Minutes the local time is ahead of UTC at that moment.
    fn tz_offset(&mut self, utc_ms: f64) -> f64;
    /// 0 ≤ r < 1.
    fn random(&mut self) -> f64;
    /// A real clock for the script time limit, whatever `now_ms` says.
    fn wall_ms(&mut self) -> f64;
    fn as_any(&mut self) -> &mut dyn Any;
    /// Objects the host keeps alive.
    fn roots(&mut self, out: &mut Vec<ObjRef>);
    /// Extra references needed when collection interrupts an active script.
    fn active_roots(&mut self, _out: &mut Vec<ObjRef>) {}
    /// A display object was made, its constructor not yet run.
    fn allocated(&mut self, _obj: ObjRef, _id: u64) {}
    /// What the host keeps alive through a live object.
    fn visit(&mut self, _native: &NativeData, _out: &mut Vec<ObjRef>) {}
}

/// Classes the VM refers to itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct Known {
    pub object: ClassId,
    pub class: ClassId,
    pub function: ClassId,
    pub array: ClassId,
    pub string: ClassId,
    pub int: ClassId,
    pub uint: ClassId,
    pub number: ClassId,
    pub boolean: ClassId,
    pub namespace: ClassId,
    pub qname: ClassId,
    pub xml: ClassId,
    pub xml_list: ClassId,
    pub date: ClassId,
    pub regexp: ClassId,
    pub error: ClassId,
    pub vector: ClassId,
    pub vec_int: ClassId,
    pub vec_uint: ClassId,
    pub vec_number: ClassId,
    pub vec_object: ClassId,
    pub byte_array: ClassId,
    pub dictionary: ClassId,
    pub math: ClassId,
}

/// Names the VM looks up itself.
#[derive(Debug, Clone, Copy)]
pub struct Atoms {
    pub constructor: Atom,
    pub prototype: Atom,
    pub to_string: Atom,
    pub value_of: Atom,
    pub length: Atom,
    pub callee: Atom,
    pub to_json: Atom,
}

pub struct Avm2 {
    pub heap: Heap<Object>,
    pub names: Names,
    pub classes: Vec<ClassDef>,
    pub methods: Vec<Method>,
    pub scripts: Vec<Script>,
    pub domains: Vec<Domain>,
    pub known: Known,
    pub atoms: Atoms,
    pub native: FxMap<&'static str, ClassId>,
    pub vectors: FxMap<Ty, ClassId>,
    /// `registerClassAlias`.
    pub aliases: Vec<(AvmStr, ClassId)>,
    /// The value stack; it never moves.
    stack: Box<[Value]>,
    /// The first free register.
    pub sp: usize,
    /// Calls in progress.
    pub depth: u32,
    /// Of those, runs of the interpreter loop inside one another.
    pub nesting: u32,
    /// The calls in progress, innermost last.
    pub(crate) frames: Vec<interp::Frame>,
    /// `wall_ms` after which scripts time out.
    pub deadline: f64,
    pub time_limit_ms: f64,
    pub max_depth: u32,
    ticks: u32,
    /// Temporary roots natives push.
    pub roots: Vec<ObjRef>,
    pub profiling: bool,
    prof_last: f64,
    pub current_domain: DomainId,
    pub swf_version: u8,
    pub console_errors: u32,
    /// Declared but missing native members that were called.
    pub missing: Vec<String>,
}

pub const STACK: usize = 1 << 17;
/// Flash allows about this many frames of ordinary functions.
pub const MAX_DEPTH: u32 = 1024;

impl Default for ClassId {
    fn default() -> Self {
        ClassId(0)
    }
}

/// The VM and the player around it, as natives see them.
pub struct Cx<'a> {
    pub avm: &'a mut Avm2,
    pub host: &'a mut dyn Host,
}

impl Default for Avm2 {
    fn default() -> Self {
        Avm2::new(&[])
    }
}

impl Avm2 {
    /// A VM with the built-in classes and the given packs.
    pub fn new(packs: &[Pack]) -> Avm2 {
        let mut names = Names::default();
        let atoms = Atoms {
            constructor: names.atom("constructor"),
            prototype: names.atom("prototype"),
            to_string: names.atom("toString"),
            value_of: names.atom("valueOf"),
            length: names.atom("length"),
            callee: names.atom("callee"),
            to_json: names.atom("toJSON"),
        };
        let gname = QName { ns: PUBLIC, name: names.atom("global") };
        let mut avm = Avm2 {
            heap: Heap::new(),
            names,
            classes: Vec::new(),
            methods: Vec::new(),
            scripts: Vec::new(),
            domains: vec![Domain::default()],
            known: Known::default(),
            atoms,
            native: FxMap::default(),
            vectors: FxMap::default(),
            aliases: Vec::new(),
            stack: vec![Value::Undefined; STACK].into_boxed_slice(),
            sp: 0,
            depth: 0,
            nesting: 0,
            frames: Vec::new(),
            deadline: f64::INFINITY,
            time_limit_ms: 15_000.0,
            max_depth: MAX_DEPTH,
            ticks: 0,
            roots: Vec::new(),
            profiling: false,
            prof_last: 0.0,
            current_domain: DomainId(0),
            swf_version: 10,
            console_errors: 0,
            missing: Vec::new(),
        };
        // Class 0 is the player's global object.
        let mut g = ClassDef::empty(gname, ClassId(0));
        g.single = true;
        avm.classes.push(g);
        avm.scripts.push(Script {
            abc: None,
            class: ClassId(0),
            global: None,
            init: None,
            state: RunState::Done,
            domain: DomainId(0),
        });
        let mut all: Vec<Pack> = builtins::packs();
        all.extend(packs.iter().map(|p| Pack { decls: p.decls, fns: p.fns, allocs: p.allocs }));
        avm.install(&all);
        avm
    }

    /// Creates the native classes' objects once they are all declared.
    pub(crate) fn bootstrap(&mut self) {
        let c = |n: &str| self.native_class(n);
        self.known = Known {
            object: c("Object"),
            class: c("Class"),
            function: c("Function"),
            array: c("Array"),
            string: c("String"),
            int: c("int"),
            uint: c("uint"),
            number: c("Number"),
            boolean: c("Boolean"),
            namespace: c("Namespace"),
            qname: c("QName"),
            xml: c("XML"),
            xml_list: c("XMLList"),
            date: c("Date"),
            regexp: c("RegExp"),
            error: c("Error"),
            vector: c("Vector"),
            vec_int: c("Vector$int"),
            vec_uint: c("Vector$uint"),
            vec_number: c("Vector$Number"),
            vec_object: c("Vector$object"),
            byte_array: c("ByteArray"),
            dictionary: c("Dictionary"),
            math: c("Math"),
        };
        for (id, n, e) in [
            (self.known.vec_int, "Vector.<int>", Ty::Int),
            (self.known.vec_uint, "Vector.<uint>", Ty::Uint),
            (self.known.vec_number, "Vector.<Number>", Ty::Number),
            (self.known.vec_object, "Vector.<*>", Ty::Any),
        ] {
            let a = self.names.atom(n);
            self.classes[id.0 as usize].name.name = a;
            let meta = self.classes[id.0 as usize].meta;
            self.classes[meta.0 as usize].name.name = a;
            self.classes[id.0 as usize].elem = Some(e);
        }
        // The global object is an ordinary dynamic object.
        let o = self.known.object;
        self.classes[0].supers = vec![o, ClassId(0)];
        self.classes[0].super_class = Some(o);
        let order: Vec<ClassId> = (0..self.classes.len() as u32)
            .map(ClassId)
            .filter(|c| self.classes[c.0 as usize].meta != *c)
            .collect();
        for id in order {
            self.make_class_object(id);
        }
        builtins::object::prototype(self);
        // `Class` objects made before Class.prototype existed.
        let cp = self.classes[self.known.class.0 as usize].prototype;
        for i in 0..self.classes.len() {
            if let Some(obj) = self.classes[i].object {
                self.heap.get_mut(obj).proto = cp;
            }
        }
        let names: Vec<(QName, Value)> = [
            ("NaN", Value::Number(f64::NAN)),
            ("Infinity", Value::Number(f64::INFINITY)),
            ("undefined", Value::Undefined),
        ]
        .into_iter()
        .map(|(n, v)| (self.names.qname(n), v))
        .collect();
        for (q, v) in names {
            let ty = if matches!(v, Value::Undefined) { Ty::Any } else { Ty::Number };
            self.classes[0].add_slot(q, object::TyRef::Known(ty), v, true);
        }
        // Declared names and the global's slots.
        let defs: Vec<(Atom, Vec<(names::NsId, object::Prop)>)> =
            self.classes[0].props.iter().map(|(n, l)| (*n, l.list())).collect();
        for (n, l) in defs {
            for (ns, _) in l {
                self.domains[0].defs.insert(QName { ns, name: n }, 0);
            }
        }
        let mut slots: Vec<Value> = self.classes[0].defaults.to_vec();
        for (i, s) in slots.iter_mut().enumerate() {
            if let object::TyRef::Known(Ty::Class(meta)) = self.classes[0].slots[i].ty {
                if let Some(c) = self.classes[meta.0 as usize].meta_of {
                    *s = self.classes[c.0 as usize].object.into();
                }
            }
        }
        let proto = self.classes[o.0 as usize].prototype;
        let g = self.heap.alloc(Object {
            class: ClassId(0),
            proto,
            slots: slots.into_boxed_slice(),
            ext: None,
            native: NativeData::None,
        });
        self.scripts[0].global = Some(g);
        self.classes[0].scope = Rc::new(Scope { objs: vec![(Value::Obj(g), false)] });
    }

    #[inline]
    pub fn class(&self, c: ClassId) -> &ClassDef {
        &self.classes[c.0 as usize]
    }

    /// Makes the class object and prototype of a linked class.
    pub fn make_class_object(&mut self, id: ClassId) -> ObjRef {
        let d = &self.classes[id.0 as usize];
        if let Some(o) = d.object {
            return o;
        }
        let meta = d.meta;
        let base = d.super_class.and_then(|b| self.classes[b.0 as usize].prototype);
        let cproto = self.classes[self.known.class.0 as usize].prototype;
        let object = self.known.object;
        let slots = self.classes[meta.0 as usize].defaults.to_vec().into_boxed_slice();
        let o = self.heap.alloc(Object { class: meta, proto: cproto, slots, ext: None, native: NativeData::Class(id) });
        let p = self.heap.alloc(Object {
            class: object,
            proto: base,
            slots: Box::new([]),
            ext: None,
            native: NativeData::Proto(id),
        });
        let k = object::Key::atom(self.atoms.constructor);
        self.heap.get_mut(p).dynamic_mut().insert(k, Value::Obj(o), None, true);
        let d = &mut self.classes[id.0 as usize];
        d.object = Some(o);
        d.prototype = Some(p);
        o
    }

    #[inline]
    pub fn class_of(&self, v: &Value) -> ClassId {
        match v {
            Value::Obj(o) => self.heap.get(*o).class,
            Value::Int(_) => self.known.int,
            Value::Uint(_) => self.known.uint,
            Value::Number(_) => self.known.number,
            Value::Bool(_) => self.known.boolean,
            Value::Str(_) => self.known.string,
            Value::Undefined | Value::Null => self.known.object,
        }
    }

    pub fn is_subclass(&self, c: ClassId, of: ClassId) -> bool {
        let d = &self.classes[c.0 as usize];
        let depth = self.classes[of.0 as usize].supers.len() - 1;
        d.supers.get(depth) == Some(&of) || (self.classes[of.0 as usize].interface && d.interfaces.contains(&of))
    }

    /// The instance class a class object stands for.
    pub fn as_class(&self, v: &Value) -> Option<ClassId> {
        match &self.heap.get(v.obj()?).native {
            NativeData::Class(c) => Some(*c),
            _ => None,
        }
    }

    /// `v is T`.
    pub fn is_type(&self, v: &Value, t: Ty) -> bool {
        match t {
            Ty::Any => true,
            Ty::Void => matches!(v, Value::Undefined),
            Ty::Null => matches!(v, Value::Null),
            Ty::Int => match v {
                Value::Int(_) => true,
                Value::Uint(u) => *u <= i32::MAX as u32,
                Value::Number(n) => *n == *n as i32 as f64,
                _ => false,
            },
            Ty::Uint => match v {
                Value::Uint(_) => true,
                Value::Int(i) => *i >= 0,
                Value::Number(n) => *n == *n as u32 as f64,
                _ => false,
            },
            Ty::Number => v.is_numeric(),
            Ty::Boolean => matches!(v, Value::Bool(_)),
            Ty::String => matches!(v, Value::Str(_)),
            Ty::Class(c) => {
                if c == self.known.object {
                    return !v.is_nullish();
                }
                match v {
                    Value::Obj(o) => self.is_subclass(self.heap.get(*o).class, c),
                    _ => false,
                }
            }
        }
    }

    /// An object of a class with its slots at their defaults.
    pub fn alloc(&mut self, class: ClassId, native: NativeData) -> ObjRef {
        let d = &self.classes[class.0 as usize];
        let slots = d.defaults.to_vec().into_boxed_slice();
        let proto = d.prototype;
        self.heap.alloc(Object { class, proto, slots, ext: None, native })
    }

    pub fn new_array(&mut self, v: Vec<Value>) -> Value {
        let c = self.known.array;
        Value::Obj(self.alloc(c, NativeData::Array(v)))
    }

    pub fn new_object(&mut self) -> ObjRef {
        let c = self.known.object;
        self.alloc(c, NativeData::None)
    }

    /// A vector of the class `Vector.<elem>`.
    pub fn new_vector(&mut self, elem: Ty, v: Vec<Value>) -> Value {
        use object::{VecData, VecObj};
        let c = self.vector_class(elem);
        let fixed = false;
        let n = match elem {
            Ty::Int => NativeData::VecInt(Box::new(VecData {
                v: v.iter().map(|x| value::to_i32(x.prim_number())).collect(),
                fixed,
            })),
            Ty::Uint => NativeData::VecUint(Box::new(VecData {
                v: v.iter().map(|x| value::to_u32(x.prim_number())).collect(),
                fixed,
            })),
            Ty::Number => {
                NativeData::VecNumber(Box::new(VecData { v: v.iter().map(|x| x.prim_number()).collect(), fixed }))
            }
            ty => NativeData::VecObj(Box::new(VecObj { v, fixed, ty })),
        };
        Value::Obj(self.alloc(c, n))
    }

    /// Sets a dynamic property by name.
    pub fn set_dynamic(&mut self, o: ObjRef, name: &str, v: Value) {
        let a = AvmStr::from(name);
        let k = self.key(&a);
        self.heap.get_mut(o).dynamic_mut().set(k, v);
    }

    pub fn get_dynamic(&mut self, o: ObjRef, name: &str) -> Option<Value> {
        let a = AvmStr::from(name);
        let k = self.key(&a);
        self.heap.get(o).dynamic().and_then(|d| d.get(k)).cloned()
    }

    /// The dynamic key a name spells: an index when it is one.
    pub fn key(&mut self, s: &AvmStr) -> object::Key {
        match s.as_index() {
            Some(i) => object::Key::index(i),
            None => object::Key::atom(self.names.intern(s)),
        }
    }

    pub fn key_value(&self, k: object::Key) -> Value {
        match k.kind() {
            object::KeyKind::Atom(a) => Value::Str(self.names.str(a).clone()),
            object::KeyKind::Index(i) if i <= i32::MAX as u32 => Value::Int(i as i32),
            object::KeyKind::Index(i) => Value::Number(i as f64),
            object::KeyKind::Object => Value::Undefined,
        }
    }

    /// Frees what nothing refers to. Only between scripts, or at a safe
    /// point where every live value is on the value stack.
    pub fn collect(&mut self, host: &mut dyn Host) {
        let mut out: Vec<ObjRef> = self.roots.clone();
        host.roots(&mut out);
        if !self.frames.is_empty() {
            host.active_roots(&mut out);
        }
        for v in &self.stack[..self.sp] {
            v.trace(&mut out);
        }
        for d in &self.classes {
            out.extend(d.object);
            out.extend(d.prototype);
            d.scope.trace(&mut out);
        }
        out.extend(self.frames.iter().filter_map(|f| f.made));
        for f in &self.frames {
            f.scope.trace(&mut out);
        }
        for s in &self.scripts {
            out.extend(s.global);
        }
        for d in &self.domains {
            out.extend(d.memory);
        }
        self.heap.collect_with(&out, &mut |o, out| host.visit(&o.native, out));
    }

    /// What a method is called in traces: `Class/method`.
    pub fn method_name(&self, m: MethodId) -> String {
        let Some(x) = self.methods.get(m.0 as usize) else {
            return String::new();
        };
        let n = self.names.str(x.name).to_string();
        let n = if n.is_empty() { "<anonymous>".to_string() } else { n };
        match x.owner {
            Some(c) => format!("{}/{n}", self.class_name(c)),
            None => n,
        }
    }

    /// Property operations of every compiled method, by kind.
    pub fn ir_stats(&self) -> Vec<(String, ir::IrCounts)> {
        self.methods
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.code.as_ref().map(|c| (self.method_name(MethodId(i as u32)), c.counts)))
            .collect()
    }

    /// Self time (ms), calls and property counts of the methods run while
    /// `profiling`, most expensive first; clears the totals.
    pub fn profile(&mut self) -> Vec<(String, f64, u32, ir::IrCounts)> {
        let mut v: Vec<(String, f64, u32, ir::IrCounts)> = Vec::new();
        for i in 0..self.methods.len() {
            let (t, n) = self.methods[i].prof.replace((0.0, 0));
            if n > 0 {
                let c = self.methods[i].code.as_ref().map(|c| c.counts).unwrap_or_default();
                v.push((self.method_name(MethodId(i as u32)), t, n, c));
            }
        }
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    }
}

impl Cx<'_> {
    /// An AS3 error of a built-in class, ready to return as `Err`.
    pub fn error(&mut self, class: &str, id: i32, msg: &str) -> Avm2Error {
        let c = self.avm.native_class(class);
        let text = if id != 0 { format!("Error #{id}: {msg}") } else { msg.to_string() };
        let st = self.stack_trace();
        let o = self.avm.alloc(c, NativeData::None);
        let name = self.avm.names.str(self.avm.class(c).name.name).clone();
        let s = &mut self.avm.heap.get_mut(o).slots;
        s[0] = Value::from(text);
        s[1] = Value::Str(name);
        s[2] = Value::Int(id);
        s[3] = Value::from(st);
        Avm2Error::Thrown(Value::Obj(o))
    }

    pub fn type_error(&mut self, id: i32, msg: &str) -> Avm2Error {
        self.error("TypeError", id, msg)
    }

    pub fn arg_error(&mut self, id: i32, msg: &str) -> Avm2Error {
        self.error("ArgumentError", id, msg)
    }

    pub fn range_error(&mut self, id: i32, msg: &str) -> Avm2Error {
        self.error("RangeError", id, msg)
    }

    pub fn ref_error(&mut self, id: i32, msg: &str) -> Avm2Error {
        self.error("ReferenceError", id, msg)
    }

    pub fn null_error(&mut self, v: &Value) -> Avm2Error {
        if matches!(v, Value::Undefined) {
            self.type_error(1010, "A term is undefined and has no properties.")
        } else {
            self.type_error(1009, "Cannot access a property or method of a null object reference.")
        }
    }

    /// `#2007: Parameter x must be non-null.`
    pub fn null_param(&mut self, name: &str) -> Avm2Error {
        self.type_error(2007, &format!("Parameter {name} must be non-null."))
    }

    pub fn stack_trace(&self) -> String {
        let mut s = String::new();
        for f in self.avm.frames.iter().rev().take(24) {
            s.push_str("\n\tat ");
            s.push_str(&self.avm.method_name(f.method));
            s.push_str("()");
        }
        s
    }

    /// An error as the player reports it when nothing catches it.
    pub fn describe_error(&mut self, e: &Avm2Error) -> String {
        match e {
            Avm2Error::Timeout => "Error #1502: A script has executed for longer than the default timeout period.".into(),
            Avm2Error::RecursionLimit => "Error #1023: Stack overflow occurred.".into(),
            Avm2Error::Thrown(v) => {
                let t = self.to_str(v).map(|s| s.to_string()).unwrap_or_else(|_| "?".into());
                match v.obj().map(|o| self.avm.heap.get(o)) {
                    Some(o) if self.avm.is_subclass(o.class, self.avm.known.error) => {
                        format!("{t}{}", if let Value::Str(s) = &o.slots[3] { s.to_string() } else { String::new() })
                    }
                    _ => t,
                }
            }
        }
    }

    pub fn this_obj(&mut self, this: &Value) -> Res<ObjRef> {
        match this {
            Value::Obj(o) => Ok(*o),
            v => Err(self.null_error(v)),
        }
    }

    #[inline]
    pub fn slot(&self, o: &Value, i: usize) -> Value {
        match o {
            Value::Obj(o) => self.avm.heap.get(*o).slots.get(i).cloned().unwrap_or_default(),
            _ => Value::Undefined,
        }
    }

    pub fn slot_num(&self, o: &Value, i: usize) -> f64 {
        match o {
            Value::Obj(o) => self.avm.heap.get(*o).slots.get(i).map_or(f64::NAN, |v| v.prim_number()),
            _ => f64::NAN,
        }
    }

    #[inline]
    pub fn set_slot(&mut self, o: &Value, i: usize, v: Value) {
        if let Value::Obj(o) = o {
            if let Some(s) = self.avm.heap.get_mut(*o).slots.get_mut(i) {
                *s = v;
            }
        }
    }

    // Arguments, with their defaults.

    pub fn num(&mut self, a: &[Value], i: usize, def: f64) -> Res<f64> {
        match a.get(i) {
            Some(v) => self.to_num(v),
            None => Ok(def),
        }
    }

    pub fn int(&mut self, a: &[Value], i: usize, def: i32) -> Res<i32> {
        match a.get(i) {
            Some(Value::Int(v)) => Ok(*v),
            Some(v) => Ok(value::to_i32(self.to_num(v)?)),
            None => Ok(def),
        }
    }

    pub fn uint(&mut self, a: &[Value], i: usize, def: u32) -> Res<u32> {
        Ok(self.int(a, i, def as i32)? as u32)
    }

    pub fn boolean(&self, a: &[Value], i: usize, def: bool) -> bool {
        a.get(i).map_or(def, |v| v.truthy())
    }

    /// A String parameter: null stays `None`.
    pub fn opt_str(&mut self, a: &[Value], i: usize) -> Res<Option<AvmStr>> {
        match a.get(i) {
            None | Some(Value::Null | Value::Undefined) => Ok(None),
            Some(v) => Ok(Some(self.to_str(v)?)),
        }
    }

    pub fn string(&mut self, a: &[Value], i: usize, def: &str) -> Res<AvmStr> {
        match a.get(i) {
            None => Ok(def.into()),
            Some(v) => self.to_str(v),
        }
    }

    /// Constructs a native class by name.
    pub fn make(&mut self, class: &str, args: &[Value]) -> Res<Value> {
        let c = self.avm.native_class(class);
        self.construct_class(c, args)
    }

    pub fn is(&self, v: &Value, class: &str) -> bool {
        let c = self.avm.native_class(class);
        self.avm.is_type(v, Ty::Class(c))
    }

    pub fn trace(&mut self, s: &str) {
        self.host.trace(s);
    }

    /// Runs a script's initialiser unless it has run, and returns its
    /// global object.
    pub fn script_global(&mut self, s: u32) -> Res<ObjRef> {
        let i = s as usize;
        if let Some(g) = self.avm.scripts[i].global {
            return Ok(g);
        }
        let class = self.avm.scripts[i].class;
        self.avm.classes[class.0 as usize].prototype = self.avm.class(self.avm.known.object).prototype;
        let g = self.avm.alloc(class, NativeData::None);
        self.avm.scripts[i].global = Some(g);
        self.avm.scripts[i].state = RunState::Running;
        self.avm.classes[class.0 as usize].scope = Rc::new(Scope { objs: vec![(Value::Obj(g), false)] });
        // Function traits hold their functions before any code runs.
        if let Some(abc) = self.avm.scripts[i].abc.clone() {
            let k = i as u32 - abc.script_base;
            for t in &abc.file.scripts[k as usize].traits {
                if let flint_swf::abc::TraitKind::Function { function, .. } = t.kind {
                    let m = &abc.mns[t.name as usize];
                    if let (Some(a), Some(object::Prop::Slot(n))) =
                        (m.atom(), m.atom().and_then(|a| self.avm.class(class).find(a, m.nss())))
                    {
                        let scope = Rc::clone(&self.avm.class(class).scope);
                        let f = self.avm.new_function(Func::Abc(abc.method_id(function)), scope, None, Some(class), a);
                        self.avm.heap.get_mut(g).slots[n as usize] = Value::Obj(f);
                    }
                }
            }
        }
        let r = match self.avm.scripts[i].init {
            Some(m) => {
                let scope = Rc::new(Scope::default());
                self.invoke(Func::Abc(m), &scope, &Value::Obj(g), &[]).map(|_| ())
            }
            None => Ok(()),
        };
        self.avm.scripts[i].state = RunState::Done;
        r.map(|_| g)
    }

    /// The value of a definition by qualified name (`pkg::Name` or
    /// `pkg.Name`), running its script if need be.
    pub fn definition(&mut self, domain: DomainId, name: &str) -> Res<Option<Value>> {
        let name = match name.rsplit_once("::") {
            Some(_) => name.to_string(),
            None => match name.rsplit_once('.') {
                Some((p, n)) if !name.contains('<') => format!("{p}::{n}"),
                _ => name.to_string(),
            },
        };
        if let Some(inner) = name.strip_prefix("__AS3__.vec::Vector.<").and_then(|n| n.strip_suffix('>')) {
            let inner = inner.trim().to_string();
            let t = if inner == "*" {
                Some(Ty::Any)
            } else {
                let v = self.definition(domain, &inner)?;
                v.and_then(|v| self.avm.as_class(&v)).map(|c| self.avm.class_ty(c))
            };
            return Ok(t.map(|t| {
                let c = self.avm.vector_class(t);
                self.avm.class(c).object.into()
            }));
        }
        let q = self.avm.names.qname(&name);
        let Some((s, p)) = self.avm.find_def(domain, q.name, &[q.ns]) else {
            return Ok(None);
        };
        let g = self.script_global(s)?;
        match p {
            object::Prop::Slot(i) => Ok(Some(self.avm.heap.get(g).slots[i as usize].clone())),
            object::Prop::Method(d) => Ok(Some(self.bound_method(&Value::Obj(g), d))),
            _ => Ok(None),
        }
    }

    /// The method as a closure bound to its object; the same one each time.
    pub fn bound_method(&mut self, this: &Value, disp: u32) -> Value {
        if let Value::Obj(o) = this {
            if let Some(e) = &self.avm.heap.get(*o).ext {
                if let Some(b) = e.bound.iter().find(|b| b.0 == disp) {
                    return Value::Obj(b.1);
                }
            }
        }
        let c = self.avm.class_of(this);
        let e = self.avm.class(c).vtable[disp as usize].clone();
        let scope = Rc::clone(&self.avm.class(e.def).scope);
        let f = self.avm.new_function(e.func, scope, Some(this.clone()), Some(e.def), e.name);
        if let Value::Obj(o) = this {
            self.avm.heap.get_mut(*o).ext.get_or_insert_with(Default::default).bound.push((disp, f));
        }
        Value::Obj(f)
    }

    /// Starts the time limit of a script the player is about to run.
    pub fn arm(&mut self) {
        if self.avm.nesting == 0 {
            self.avm.deadline = self.host.wall_ms() + self.avm.time_limit_ms;
        }
    }
}

impl Avm2 {
    pub fn new_function(
        &mut self,
        func: Func,
        scope: Rc<Scope>,
        this: Option<Value>,
        def: Option<ClassId>,
        name: Atom,
    ) -> ObjRef {
        let c = self.known.function;
        self.alloc(c, NativeData::Func(Box::new(object::FuncData { func, scope, this, def, name })))
    }

    /// Every class, interface and package-level function registered in the
    /// player domain, with all instance, static and prototype member names.
    pub fn registered_definitions(&self) -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
        use std::collections::{BTreeMap, BTreeSet};
        let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for q in self.domains[domain::PLAYER.0 as usize].defs.keys() {
            out.entry(self.names.qname_str(*q)).or_default();
        }
        // `void` is a built-in type keyword handled directly by link/verify.
        out.entry("void".into()).or_default();
        let add_dyn = |o: ObjRef, set: &mut BTreeSet<String>| {
            if let Some(ext) = &self.heap.get(o).ext {
                for (k, _, _) in ext.props.iter_all() {
                    if let object::KeyKind::Atom(a) = k.kind() {
                        set.insert(self.names.str(a).to_string());
                    }
                }
            }
        };
        for (i, c) in self.classes.iter().enumerate() {
            if i == 0 || c.meta_of.is_some() {
                continue;
            }
            let name = self.names.qname_str(c.name);
            let set = out.entry(name).or_default();
            for &a in c.props.keys() {
                set.insert(self.names.str(a).to_string());
            }
            let meta = &self.classes[c.meta.0 as usize];
            for &a in meta.props.keys() {
                set.insert(self.names.str(a).to_string());
            }
            // Prototype chain (including Object.prototype) and Class static props.
            for &sup in &c.supers {
                if let Some(p) = self.classes[sup.0 as usize].prototype {
                    add_dyn(p, set);
                }
            }
            if let Some(obj) = c.object {
                add_dyn(obj, set);
                let obj_class = self.heap.get(obj).class;
                for &a in self.classes[obj_class.0 as usize].props.keys() {
                    set.insert(self.names.str(a).to_string());
                }
            }
        }
        out
    }
}

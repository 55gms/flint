//! Loading an ABC: interning its pools and turning its classes, scripts and
//! activation scopes into `ClassDef`s the first time they are needed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use flint_swf::abc::{AbcFile, Multiname, Trait, TraitKind, parse_abc};

use crate::Avm2;
use crate::domain::DomainId;
use crate::names::{AS3_URI, Atom, Mn, MnName, MnNs, NsId, NsKind, PUBLIC, QName};
use crate::object::{ClassDef, ClassId, Func, Method, MethodId, Prop, Ty, TyRef, VtEntry};
use crate::value::Value;

pub struct Abc {
    /// Borrows from `_data`.
    pub file: AbcFile<'static>,
    _data: Rc<[u8]>,
    pub domain: DomainId,
    pub strings: Vec<Atom>,
    pub ns: Vec<NsId>,
    pub mns: Vec<Rc<Mn>>,
    /// The first of this ABC's methods in `Avm2::methods`.
    pub method_base: u32,
    /// The first of its scripts in `Avm2::scripts`.
    pub script_base: u32,
    pub classes: RefCell<Vec<Option<ClassId>>>,
    linking: RefCell<Vec<bool>>,
}

impl std::fmt::Debug for Abc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Abc")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    Waiting,
    Running,
    Done,
}

pub struct Script {
    pub abc: Option<Rc<Abc>>,
    pub class: ClassId,
    pub global: Option<flint_heap::ObjRef>,
    pub init: Option<MethodId>,
    pub state: RunState,
    pub domain: DomainId,
}

impl Abc {
    pub fn method_id(&self, i: u32) -> MethodId {
        MethodId(self.method_base + i)
    }
}

impl Avm2 {
    /// Parses an ABC and declares its scripts' definitions. Returns the
    /// script to run (the last one), unless the ABC has none.
    pub fn load_abc(&mut self, data: Rc<[u8]>, domain: DomainId) -> Result<Option<u32>, String> {
        // SAFETY: the bytes are owned by the `Abc` next to the parsed file
        // (an `Rc` whose contents never move) and the file never leaves it
        // with the longer lifetime.
        let bytes: &'static [u8] = unsafe { std::slice::from_raw_parts(data.as_ptr(), data.len()) };
        let file = parse_abc(bytes).map_err(|e| format!("{e:?}"))?;
        let names = &mut self.names;
        let strings: Vec<Atom> =
            file.pool.strings.iter().map(|s| names.intern(&crate::strs::AvmStr::from_utf8_lenient(s.0))).collect();
        let at = |i: u32| strings.get(i as usize).copied().unwrap_or(Atom(0));
        let ns: Vec<NsId> = file
            .pool
            .namespaces
            .iter()
            .map(|n| {
                let uri = at(n.name);
                let kind = match n.kind {
                    0x05 => NsKind::Private,
                    0x17 => NsKind::Internal,
                    0x18 => NsKind::Protected,
                    0x19 => NsKind::Explicit,
                    0x1A => NsKind::StaticProtected,
                    _ => NsKind::Public,
                };
                if kind == NsKind::Public && names.str(uri).eq_str(AS3_URI) { PUBLIC } else { names.ns(kind, uri) }
            })
            .collect();
        let nsid = |i: u32| ns.get(i as usize).copied().unwrap_or(PUBLIC);
        let mn = |m: &Multiname| -> Mn {
            let name = |i: u32| if i == 0 { MnName::Any } else { MnName::Name(at(i)) };
            let one = |i: u32| if i == 0 { MnNs::Any } else { MnNs::Set(Box::new([nsid(i)])) };
            let set = |i: u32| {
                MnNs::Set(file.pool.ns_sets.get(i as usize).map(|s| s.iter().map(|n| nsid(*n)).collect()).unwrap_or_default())
            };
            let (name, ns, attr, params) = match m {
                Multiname::Any => (MnName::Any, MnNs::Any, false, None),
                Multiname::QName { ns, name: n, attr } => (name(*n), one(*ns), *attr, None),
                Multiname::RtQName { name: n, attr } => (name(*n), MnNs::Runtime, *attr, None),
                Multiname::RtQNameL { attr } => (MnName::Runtime, MnNs::Runtime, *attr, None),
                Multiname::Multiname { name: n, ns_set, attr } => (name(*n), set(*ns_set), *attr, None),
                Multiname::MultinameL { ns_set, attr } => (MnName::Runtime, set(*ns_set), *attr, None),
                Multiname::TypeName { base, params } => {
                    (MnName::Any, MnNs::Any, false, Some((*base, params.clone())))
                }
            };
            let public = match &ns {
                MnNs::Any => true,
                MnNs::Set(s) => s.contains(&PUBLIC),
                MnNs::Runtime => false,
            };
            Mn { name, ns, attr, public, params }
        };
        let mns: Vec<Rc<Mn>> = file.pool.multinames.iter().map(|m| Rc::new(mn(m))).collect();

        let mut body_of = vec![None; file.methods.len()];
        for (i, b) in file.bodies.iter().enumerate() {
            if let Some(m) = body_of.get_mut(b.method as usize) {
                *m = Some(i as u32);
            }
        }
        let (nc, ns_count) = (file.classes.len(), file.scripts.len());
        let abc = Rc::new(Abc {
            file,
            _data: data,
            domain,
            strings,
            ns,
            mns,
            method_base: self.methods.len() as u32,
            script_base: self.scripts.len() as u32,
            classes: RefCell::new(vec![None; nc]),
            linking: RefCell::new(vec![false; nc]),
        });
        for (i, body) in body_of.into_iter().enumerate() {
            let m = &abc.file.methods[i];
            self.methods.push(Method {
                abc: Rc::clone(&abc),
                idx: i as u32,
                body,
                code: None,
                loose: None,
                bad: None,
                owner: None,
                name: abc.strings.get(m.name as usize).copied().unwrap_or(Atom(0)),
                prof: Cell::new((0.0, 0)),
            });
        }
        for s in &abc.file.scripts {
            let id = ClassId(self.classes.len() as u32);
            let name = QName { ns: PUBLIC, name: self.names.atom("global") };
            let mut d = ClassDef::empty(name, id);
            let object = self.known.object;
            d.inherit(&mut self.classes[object.0 as usize], object, id);
            d.single = true;
            self.classes.push(d);
            self.add_traits(&abc, id, &s.traits);
            if let Some(m) = self.methods.get_mut(abc.method_id(s.init).0 as usize) {
                m.owner = Some(id);
            }
            let sid = self.scripts.len() as u32;
            for t in &s.traits {
                if let Some(q) = self.trait_name(&abc, t) {
                    self.domains[domain.0 as usize].defs.entry(q).or_insert(sid);
                }
            }
            self.scripts.push(Script {
                abc: Some(Rc::clone(&abc)),
                class: id,
                global: None,
                init: Some(abc.method_id(s.init)),
                state: RunState::Waiting,
                domain,
            });
        }
        Ok((ns_count > 0).then_some(abc.script_base + ns_count as u32 - 1))
    }

    fn trait_name(&self, abc: &Abc, t: &Trait) -> Option<QName> {
        let m = abc.mns.get(t.name as usize)?;
        Some(QName { ns: m.nss().first().copied().unwrap_or(PUBLIC), name: m.atom()? })
    }

    /// A constant pool value as trait defaults and optional parameters
    /// write it.
    pub fn const_value(&self, abc: &Abc, i: u32, kind: u8) -> Value {
        let i = i as usize;
        match kind {
            0x01 => abc.strings.get(i).map(|a| Value::Str(self.names.str(*a).clone())).unwrap_or(Value::Null),
            0x03 => Value::Int(abc.file.pool.ints.get(i).copied().unwrap_or(0)),
            0x04 => Value::Uint(abc.file.pool.uints.get(i).copied().unwrap_or(0)),
            0x06 => Value::Number(abc.file.pool.doubles.get(i).copied().unwrap_or(f64::NAN)),
            0x0A => Value::Bool(false),
            0x0B => Value::Bool(true),
            0x00 => Value::Undefined,
            // Namespaces are rare here; their code reads them as null.
            _ => Value::Null,
        }
    }

    /// The value a slot of this type starts with.
    fn type_default(&self, abc: &Abc, ty: u32) -> Value {
        if ty == 0 {
            return Value::Undefined;
        }
        let Some(m) = abc.mns.get(ty as usize) else {
            return Value::Null;
        };
        if m.nss().contains(&PUBLIC) {
            if let Some(a) = m.atom() {
                let s = self.names.str(a);
                for (n, v) in [
                    ("int", Value::Int(0)),
                    ("uint", Value::Uint(0)),
                    ("Number", Value::Number(f64::NAN)),
                    ("Boolean", Value::Bool(false)),
                ] {
                    if s.eq_str(n) {
                        return v;
                    }
                }
            }
        }
        Value::Null
    }

    /// Adds traits to a class being built.
    fn add_traits(&mut self, abc: &Rc<Abc>, id: ClassId, traits: &[Trait]) {
        for t in traits {
            let Some(q) = self.trait_name(abc, t) else {
                continue;
            };
            let fixed = t.attributes & 1 != 0
                || self.names.ns_info(q.ns).kind == NsKind::Private
                || self.classes[id.0 as usize].single;
            let entry = |avm: &mut Avm2, m: u32| {
                let mid = abc.method_id(m);
                if let Some(x) = avm.methods.get_mut(mid.0 as usize) {
                    x.owner = Some(id);
                    x.name = q.name;
                }
                let ret = abc.file.methods.get(m as usize).map_or(0, |m| m.return_type);
                VtEntry { func: Func::Abc(mid), def: id, ret: TyRef::Mn(Rc::clone(abc), ret), name: q.name, fixed }
            };
            let slot = |avm: &mut Avm2, slot_id: u32, ty: TyRef, v: Value, is_const: bool| {
                let d = &mut avm.classes[id.0 as usize];
                let i = d.add_slot(q, ty, v, is_const);
                if slot_id > 0 && slot_id < 1 << 16 {
                    let k = slot_id as usize - 1;
                    if d.slot_ids.len() <= k {
                        d.slot_ids.resize(k + 1, u32::MAX);
                    }
                    d.slot_ids[k] = i;
                } else {
                    d.slot_ids.push(i);
                }
            };
            match &t.kind {
                TraitKind::Slot { slot_id, type_name, value } | TraitKind::Const { slot_id, type_name, value } => {
                    let v = match value {
                        Some((i, k)) => self.const_value(abc, *i, *k),
                        None => self.type_default(abc, *type_name),
                    };
                    // `var x:Number = 1` stores an int constant; keep the
                    // declared representation for int and uint slots.
                    let v = match (self.type_default(abc, *type_name), v) {
                        (Value::Int(_), v) if v.is_numeric() => Value::Int(crate::value::to_i32(v.prim_number())),
                        (Value::Uint(_), v) if v.is_numeric() => Value::Uint(crate::value::to_u32(v.prim_number())),
                        (Value::Number(_), v) => Value::Number(v.prim_number()),
                        (_, v) => v,
                    };
                    let c = matches!(t.kind, TraitKind::Const { .. });
                    slot(self, *slot_id, TyRef::Mn(Rc::clone(abc), *type_name), v, c);
                }
                TraitKind::Class { slot_id, class } => {
                    slot(self, *slot_id, TyRef::ClassOf(Rc::clone(abc), *class), Value::Null, true);
                }
                TraitKind::Function { slot_id, .. } => {
                    slot(self, *slot_id, TyRef::Known(Ty::Any), Value::Undefined, false);
                }
                TraitKind::Method { method, .. } => {
                    let e = entry(self, *method);
                    self.classes[id.0 as usize].add_method(q, e);
                }
                TraitKind::Getter { method, .. } => {
                    let e = entry(self, *method);
                    self.classes[id.0 as usize].add_accessor(q, e, false);
                }
                TraitKind::Setter { method, .. } => {
                    let e = entry(self, *method);
                    self.classes[id.0 as usize].add_accessor(q, e, true);
                }
            }
        }
    }

    /// The class for an ABC's class entry, linked on first use. `None` when
    /// its base class is not defined (yet).
    pub fn link_class(&mut self, abc: &Rc<Abc>, i: u32) -> Option<ClassId> {
        if let Some(c) = *abc.classes.borrow().get(i as usize)? {
            return Some(c);
        }
        if std::mem::replace(&mut abc.linking.borrow_mut()[i as usize], true) {
            return None;
        }
        let r = self.link_class_now(abc, i);
        abc.linking.borrow_mut()[i as usize] = false;
        r
    }

    fn link_class_now(&mut self, abc: &Rc<Abc>, i: u32) -> Option<ClassId> {
        let inst = abc.file.instances.get(i as usize)?;
        let nm = abc.mns.get(inst.name as usize)?;
        let name = QName { ns: nm.nss().first().copied().unwrap_or(PUBLIC), name: nm.atom()? };
        let interface = inst.flags & 4 != 0;
        let base = if inst.super_name == 0 {
            (!interface).then_some(self.known.object)
        } else {
            match self.type_of_mn(abc, inst.super_name)? {
                Ty::Class(c) => Some(c),
                Ty::Any => Some(self.known.object),
                _ => return None,
            }
        };
        let mut ifaces = Vec::new();
        for m in &inst.interfaces {
            if let Some(Ty::Class(c)) = self.type_of_mn(abc, *m) {
                ifaces.push(c);
            }
        }
        // Linking those may have linked others; ids are taken only now.
        let id = ClassId(self.classes.len() as u32);
        let meta = ClassId(id.0 + 1);
        abc.classes.borrow_mut()[i as usize] = Some(id);
        let mut d = ClassDef::empty(name, id);
        if let Some(b) = base {
            d.inherit(&mut self.classes[b.0 as usize], b, id);
        }
        d.meta = meta;
        d.sealed = inst.flags & 1 != 0;
        d.final_ = inst.flags & 2 != 0;
        d.interface = interface;
        d.abc = Some((Rc::clone(abc), i));
        d.protected = inst.protected_ns.and_then(|n| abc.ns.get(n as usize).copied());
        // The base's protected members answer to this class's protected
        // namespace too.
        let from = base.and_then(|b| self.classes[b.0 as usize].protected);
        if let (Some(p), Some(b)) = (d.protected, from) {
            if p != b {
                let copy: Vec<(Atom, Prop)> =
                    d.props.iter().filter_map(|(n, l)| l.find(&[b]).map(|p| (*n, p))).collect();
                for (n, x) in copy {
                    d.put(QName { ns: p, name: n }, x);
                }
            }
        }
        d.ctor = Some(VtEntry {
            func: Func::Abc(abc.method_id(inst.init)),
            def: id,
            ret: TyRef::Known(Ty::Any),
            name: name.name,
            fixed: true,
        });
        if let Some(x) = self.methods.get_mut(abc.method_id(inst.init).0 as usize) {
            x.owner = Some(id);
            x.name = name.name;
        }
        let mut m = ClassDef::empty(name, meta);
        m.meta_of = Some(id);
        m.single = true;
        m.abc = Some((Rc::clone(abc), i));
        self.classes.push(d);
        self.classes.push(m);
        self.add_traits(abc, id, &inst.traits);
        let cls = abc.file.classes.get(i as usize)?;
        self.add_traits(abc, meta, &cls.traits);
        self.classes[meta.0 as usize].cinit = Some(abc.method_id(cls.init));
        if let Some(x) = self.methods.get_mut(abc.method_id(cls.init).0 as usize) {
            x.owner = Some(meta);
            x.name = name.name;
        }
        let class = self.known.class;
        self.finish_meta(meta, class);
        // The methods' vtable entries moved behind `Class`'s own.
        self.implement(id, &ifaces);
        Some(id)
    }

    /// A class for a function's activation object or a catch scope.
    pub fn scope_class(&mut self, abc: &Rc<Abc>, traits: &[Trait], name: &str) -> ClassId {
        let id = ClassId(self.classes.len() as u32);
        let q = QName { ns: PUBLIC, name: self.names.atom(name) };
        let mut d = ClassDef::empty(q, id);
        let o = self.known.object;
        d.inherit(&mut self.classes[o.0 as usize], o, id);
        d.sealed = true;
        self.classes.push(d);
        self.add_traits(abc, id, traits);
        id
    }

    /// The type a multiname names, or `None` if no such class is defined.
    pub fn type_of_mn(&mut self, abc: &Rc<Abc>, i: u32) -> Option<Ty> {
        if i == 0 {
            return Some(Ty::Any);
        }
        let m = Rc::clone(abc.mns.get(i as usize)?);
        if let Some((base, params)) = &m.params {
            let vector = self.known.vector;
            if self.type_of_mn(abc, *base)? != Ty::Class(vector) {
                return None;
            }
            let p = self.type_of_mn(abc, *params.first()?)?;
            return Some(Ty::Class(self.vector_class(p)));
        }
        let name = m.atom()?;
        if m.nss().contains(&PUBLIC) && self.names.str(name).eq_str("void") {
            return Some(Ty::Void);
        }
        let (script, prop) = self.find_def(abc.domain, name, m.nss())?;
        let Prop::Slot(s) = prop else {
            return None;
        };
        let g = self.scripts[script as usize].class;
        let ty = self.classes[g.0 as usize].slots[s as usize].ty.clone();
        match self.resolve_ty(&ty)? {
            Ty::Class(meta) => {
                let c = self.classes[meta.0 as usize].meta_of?;
                Some(self.class_ty(c))
            }
            _ => None,
        }
    }

    /// The type of a class's instances.
    pub fn class_ty(&self, c: ClassId) -> Ty {
        let k = &self.known;
        if c == k.int {
            Ty::Int
        } else if c == k.uint {
            Ty::Uint
        } else if c == k.number {
            Ty::Number
        } else if c == k.boolean {
            Ty::Boolean
        } else if c == k.string {
            Ty::String
        } else {
            Ty::Class(c)
        }
    }

    pub fn resolve_ty(&mut self, t: &TyRef) -> Option<Ty> {
        match t {
            TyRef::Known(t) => Some(*t),
            TyRef::Mn(abc, i) => self.type_of_mn(abc, *i),
            TyRef::Native(n) => Some(match *n {
                "*" => Ty::Any,
                "void" => Ty::Void,
                n if n.starts_with("Vector<") => {
                    let t = self.resolve_ty(&TyRef::Native(&n[7..n.len() - 1]))?;
                    Ty::Class(self.vector_class(t))
                }
                n => {
                    let c = self.native_class(n);
                    self.class_ty(c)
                }
            }),
            TyRef::ClassOf(abc, i) => {
                let c = self.link_class(abc, *i)?;
                Some(Ty::Class(self.classes[c.0 as usize].meta))
            }
        }
    }

    /// The declared type of a slot, cached once it resolves.
    pub fn slot_type(&mut self, c: ClassId, slot: u32) -> Option<Ty> {
        let d = &self.classes[c.0 as usize];
        if let Some(t) = d.slot_ty[slot as usize].get() {
            return Some(t);
        }
        let r = d.slots[slot as usize].ty.clone();
        let t = self.resolve_ty(&r)?;
        self.classes[c.0 as usize].slot_ty[slot as usize].set(Some(t));
        Some(t)
    }

    /// The class of `Vector.<T>`.
    pub fn vector_class(&mut self, elem: Ty) -> ClassId {
        match elem {
            Ty::Int => return self.known.vec_int,
            Ty::Uint => return self.known.vec_uint,
            Ty::Number => return self.known.vec_number,
            Ty::Any => return self.known.vec_object,
            _ => {}
        }
        if let Some(c) = self.vectors.get(&elem) {
            return *c;
        }
        let base = self.known.vec_object;
        let id = ClassId(self.classes.len() as u32);
        let meta = ClassId(id.0 + 1);
        let tn = self.ty_name(elem);
        let name = QName { ns: self.classes[base.0 as usize].name.ns, name: self.names.atom(&format!("Vector.<{tn}>")) };
        let mut d = ClassDef::empty(name, id);
        d.inherit(&mut self.classes[base.0 as usize], base, id);
        let b = &self.classes[base.0 as usize];
        d.ctor = b.ctor.clone();
        d.call = b.call;
        d.meta = meta;
        d.sealed = true;
        d.final_ = true;
        d.elem = Some(elem);
        let mut m = ClassDef::empty(name, meta);
        m.meta_of = Some(id);
        self.classes.push(d);
        self.classes.push(m);
        let class = self.known.class;
        self.finish_meta(meta, class);
        self.vectors.insert(elem, id);
        self.make_class_object(id);
        id
    }

    pub fn ty_name(&self, t: Ty) -> String {
        match t {
            Ty::Any => "*".into(),
            Ty::Void => "void".into(),
            Ty::Null => "null".into(),
            Ty::Int => "int".into(),
            Ty::Uint => "uint".into(),
            Ty::Number => "Number".into(),
            Ty::Boolean => "Boolean".into(),
            Ty::String => "String".into(),
            Ty::Class(c) => self.class_name(c),
        }
    }

    /// `pkg::Name`.
    pub fn class_name(&self, c: ClassId) -> String {
        let d = &self.classes[c.0 as usize];
        let n = self.names.qname_str(d.name);
        if d.meta_of.is_some() { format!("{n}$") } else { n }
    }
}

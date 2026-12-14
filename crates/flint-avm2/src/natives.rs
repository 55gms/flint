//! Native classes: declared in a small text form, with the Rust functions
//! behind them found by name.
//!
//! ```text
//! class flash.geom::Point < Object : IFace dynamic
//!  v x:Number y:Number=1        instance variables ($ prefix for private native state)
//!  g length:Number              getter `Point.length`
//!  p name:String                getter and setter (`Point.name=`)
//!  m add:Point clone:Point      methods `Point.add` …
//!  c MAX:int=3                  static constants
//!  sv sg sp sm                  the static forms of the above
//! fn flash.utils::getTimer:int
//! ```
//!
//! `Point` in the function table is the constructor, `Point+` allocates the
//! native state, `Point()` is the call `Point(x)`, `Point!` replaces `new`.

use std::collections::HashMap;
use std::rc::Rc;

use crate::names::{Atom, NsId, PUBLIC, QName};
use crate::object::{AllocFn, ClassDef, ClassId, Func, Prop, TyRef, VtEntry};
use crate::value::Value;
use crate::{Avm2, Cx, Res};

pub type NativeFn = fn(&mut Cx, &Value, &[Value]) -> Res<Value>;

/// A set of native classes.
pub struct Pack {
    pub decls: &'static str,
    pub fns: &'static [(&'static str, NativeFn)],
    pub allocs: &'static [(&'static str, AllocFn)],
}

/// What a declared member without a Rust function does: nothing, and
/// gives its type's zero.
fn stub(ty: &str) -> NativeFn {
    match ty {
        "*" | "void" => |_, _, _| Ok(Value::Undefined),
        "int" => |_, _, _| Ok(Value::Int(0)),
        "uint" => |_, _, _| Ok(Value::Uint(0)),
        "Number" => |_, _, _| Ok(Value::Number(0.0)),
        "Boolean" => |_, _, _| Ok(Value::Bool(false)),
        _ => |_, _, _| Ok(Value::Null),
    }
}

/// A default value as the declarations write it.
fn literal(ty: &str, v: Option<&str>) -> Value {
    match (ty, v) {
        ("int", v) => Value::Int(v.map_or(0, |v| v.parse().unwrap_or(0))),
        ("uint", v) => Value::Uint(v.map_or(0, |v| {
            v.strip_prefix("0x").map_or_else(|| v.parse().unwrap_or(0), |h| u32::from_str_radix(h, 16).unwrap_or(0))
        })),
        ("Number", v) => Value::Number(v.map_or(f64::NAN, |v| v.parse().unwrap_or(f64::NAN))),
        ("Boolean", v) => Value::Bool(v == Some("true")),
        ("*", None) => Value::Undefined,
        (_, Some("null")) | (_, None) => Value::Null,
        (_, Some(v)) => Value::from(v.replace('~', " ")),
    }
}

impl Avm2 {
    /// Declares the classes of the packs in the player's own domain. Call
    /// once, before any ABC is loaded.
    pub fn install(&mut self, packs: &[Pack]) {
        let mut fns: HashMap<&'static str, NativeFn> = HashMap::new();
        let mut allocs: HashMap<&'static str, AllocFn> = HashMap::new();
        for p in packs {
            fns.extend(p.fns.iter().copied());
            allocs.extend(p.allocs.iter().copied());
        }
        let global = self.scripts[0].class;
        let internal = self.names.new_private(Atom(0));
        let mut cur: Option<(ClassId, ClassId, &'static str, NsId)> = None;
        let mut implements: Vec<(ClassId, Vec<&'static str>)> = Vec::new();
        for line in packs.iter().flat_map(|p| p.decls.lines()) {
            let mut w = line.split_whitespace();
            let Some(kind) = w.next() else {
                continue;
            };
            match kind {
                "class" | "interface" => {
                    let full = w.next().unwrap_or("");
                    let simple = full.rsplit("::").next().unwrap_or(full);
                    let q = self.names.qname(full);
                    let (mut base, mut ifaces, mut flags) = ("Object", Vec::new(), Vec::new());
                    let mut mode = 0;
                    for t in w {
                        match t {
                            "<" => mode = 1,
                            ":" => mode = 2,
                            "dynamic" | "final" | "proxy" => flags.push(t),
                            t if mode == 1 => base = t,
                            t => ifaces.push(t),
                        }
                    }
                    let id = ClassId(self.classes.len() as u32);
                    let meta = ClassId(id.0 + 1);
                    let mut d = ClassDef::empty(q, id);
                    if full != "Object" && kind == "class" {
                        let b = self.native_class(base);
                        d.inherit(&mut self.classes[b.0 as usize], b, id);
                        if let Some(c) = &self.classes[b.0 as usize].ctor {
                            d.ctor = Some(c.clone());
                        }
                    }
                    d.meta = meta;
                    d.sealed = !flags.contains(&"dynamic");
                    d.final_ = flags.contains(&"final");
                    d.proxy |= flags.contains(&"proxy");
                    d.interface = kind == "interface";
                    let mut m = ClassDef::empty(q, meta);
                    m.meta_of = Some(id);
                    m.single = true;
                    let entry = |f: NativeFn| VtEntry {
                        func: Func::Native(f),
                        def: id,
                        ret: TyRef::Known(crate::object::Ty::Any),
                        name: q.name,
                        fixed: true,
                    };
                    if let Some(f) = fns.get(simple) {
                        d.ctor = Some(entry(*f));
                    }
                    if let Some(a) = allocs.get(simple) {
                        d.alloc = Some(*a);
                    }
                    d.call = fns.get(format!("{simple}()").as_str()).copied();
                    d.construct = fns.get(format!("{simple}!").as_str()).copied();
                    self.classes.push(d);
                    self.classes.push(m);
                    self.native.insert(simple, id);
                    implements.push((id, ifaces));
                    // An interface's members live in its own namespace; Proxy's in flash_proxy.
                    let ns = if kind == "interface" {
                        let uri = full.replace("::", ":");
                        self.names.public_ns(&uri)
                    } else if flags.contains(&"proxy") {
                        self.names.proxy
                    } else {
                        PUBLIC
                    };
                    cur = Some((id, meta, simple, ns));
                    let g = &mut self.classes[global.0 as usize];
                    g.add_slot(q, TyRef::Known(crate::object::Ty::Class(meta)), Value::Null, true);
                }
                "fn" => {
                    for item in w {
                        let (name, ty) = item.rsplit_once(':').filter(|(n, _)| !n.ends_with(':')).unwrap_or((item, "*"));
                        let q = self.names.qname(name);
                        let simple = name.rsplit("::").next().unwrap_or(name);
                        let e = VtEntry {
                            func: Func::Native(fns.get(simple).copied().unwrap_or(stub(ty))),
                            def: global,
                            ret: TyRef::Native(ty),
                            name: q.name,
                            fixed: true,
                        };
                        self.classes[global.0 as usize].add_method(q, e);
                    }
                }
                _ => {
                    let Some((id, meta, simple, ns)) = cur else {
                        continue;
                    };
                    let (kind, statics) = match kind {
                        "c" => ("c", true),
                        k if k.len() == 2 => (&k[1..], true),
                        k => (k, false),
                    };
                    let on = if statics { meta } else { id };
                    for item in w {
                        let (sig, def) = match item.split_once('=') {
                            Some((s, d)) => (s, Some(d)),
                            None => (item, None),
                        };
                        let (name, ty) = sig.split_once(':').unwrap_or((sig, "*"));
                        let ns = if kind == "v" && name.starts_with('$') { internal } else { ns };
                        let q = QName { ns, name: self.names.atom(name) };
                        let key = format!("{simple}.{name}");
                        let entry = |f: Option<&NativeFn>| VtEntry {
                            func: Func::Native(f.copied().unwrap_or(stub(ty))),
                            def: on,
                            ret: TyRef::Native(ty),
                            name: q.name,
                            fixed: statics,
                        };
                        let c = &mut self.classes[on.0 as usize];
                        match kind {
                            "c" | "v" => {
                                c.add_slot(q, TyRef::Native(ty), literal(ty, def), kind == "c");
                            }
                            "m" => {
                                let f = fns.get(key.as_str());
                                // Declared again without a function of its
                                // own: the inherited one stays.
                                if f.is_some() || c.find(q.name, &[q.ns]).is_none() {
                                    c.add_method(q, entry(f));
                                }
                            }
                            "g" | "p" => {
                                let get = fns.get(key.as_str());
                                let set = fns.get(format!("{key}=").as_str());
                                if get.is_none() && set.is_none() {
                                    if c.find(q.name, &[q.ns]).is_some() {
                                        continue;
                                    }
                                    // A property nothing implements keeps
                                    // what is put in it.
                                    if kind == "p" {
                                        c.add_slot(q, TyRef::Native(ty), literal(ty, def), false);
                                        continue;
                                    }
                                }
                                c.add_accessor(q, entry(get), false);
                                if kind == "p" {
                                    c.add_accessor(q, entry(set), true);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        for (id, l) in implements {
            let l: Vec<ClassId> = l.iter().map(|n| self.native_class(n)).collect();
            self.implement(id, &l);
        }
        // Class objects' own class is `Class`; done last, once it is known.
        let class = self.native_class("Class");
        for i in 0..self.classes.len() {
            if self.classes[i].meta_of.is_some() {
                self.finish_meta(ClassId(i as u32), class);
            }
        }
        self.bootstrap();
    }

    /// A native class by its short name.
    pub fn native_class(&self, simple: &str) -> ClassId {
        match self.native.get(simple) {
            Some(c) => *c,
            None => {
                debug_assert!(false, "no native class {simple}");
                ClassId(0)
            }
        }
    }

    /// Puts `Class`'s instance members in front of a class's static ones.
    pub(crate) fn finish_meta(&mut self, meta: ClassId, class: ClassId) {
        let i = meta.0 as usize;
        let own = std::mem::replace(&mut self.classes[i], ClassDef::empty(QName { ns: PUBLIC, name: Atom(0) }, meta));
        let mut d = ClassDef::empty(own.name, meta);
        d.inherit(&mut self.classes[class.0 as usize], class, meta);
        let (slots, vt) = (d.slots.len() as u32, d.vtable.len() as u32);
        let shift = |p: Prop| match p {
            Prop::Slot(s) => Prop::Slot(s + slots),
            Prop::Method(m) => Prop::Method(m + vt),
            Prop::Accessor { get, set } => Prop::Accessor { get: get.map(|g| g + vt), set: set.map(|s| s + vt) },
        };
        for (n, l) in own.props.iter() {
            for (ns, p) in l.list() {
                d.put(QName { ns, name: *n }, shift(p));
            }
        }
        d.slots.extend(&own.slots);
        d.slot_ty.extend(&own.slot_ty);
        d.defaults.extend(&own.defaults);
        d.vtable.extend(&own.vtable);
        d.slot_ids = own.slot_ids.iter().map(|s| s.saturating_add(slots)).collect();
        d.meta_of = own.meta_of;
        d.abc = own.abc;
        d.cinit = own.cinit;
        d.scope = Rc::clone(&own.scope);
        d.single = true;
        // Classes take new properties at run time.
        d.sealed = false;
        d.alloc = None;
        self.classes[i] = d;
    }

    /// Records interfaces (and theirs) on a class and names its public
    /// members under their namespaces.
    pub(crate) fn implement(&mut self, id: ClassId, list: &[ClassId]) {
        let mut all: Vec<ClassId> = self.classes[id.0 as usize].interfaces.clone();
        for i in list {
            let c = &self.classes[i.0 as usize];
            for x in c.interfaces.iter().chain([i]) {
                if !all.contains(x) {
                    all.push(*x);
                }
            }
        }
        if self.classes[id.0 as usize].interface {
            // An interface inherits its parents' members (as types only).
            for i in &all {
                if i == &id {
                    continue;
                }
                let names: Vec<(Atom, Vec<(NsId, Prop)>)> =
                    self.classes[i.0 as usize].props.iter().map(|(n, l)| (*n, l.list())).collect();
                let vt = self.classes[i.0 as usize].vtable.to_vec();
                let d = &mut self.classes[id.0 as usize];
                let base = d.vtable.len() as u32;
                vt.into_iter().for_each(|e| d.vtable.push(e));
                for (n, l) in names {
                    for (ns, p) in l {
                        let p = match p {
                            Prop::Method(m) => Prop::Method(m + base),
                            Prop::Accessor { get, set } => {
                                Prop::Accessor { get: get.map(|g| g + base), set: set.map(|s| s + base) }
                            }
                            p => p,
                        };
                        if d.find(n, &[ns]).is_none() {
                            d.put(QName { ns, name: n }, p);
                        }
                    }
                }
            }
        } else {
            for i in &all {
                let names: Vec<(Atom, Vec<(NsId, Prop)>)> =
                    self.classes[i.0 as usize].props.iter().map(|(n, l)| (*n, l.list())).collect();
                let d = &mut self.classes[id.0 as usize];
                for (n, l) in names {
                    if let Some(p) = d.find(n, &[PUBLIC]) {
                        for (ns, _) in l {
                            if ns != PUBLIC {
                                d.put(QName { ns, name: n }, p);
                            }
                        }
                    }
                }
            }
        }
        self.classes[id.0 as usize].interfaces = all;
    }
}

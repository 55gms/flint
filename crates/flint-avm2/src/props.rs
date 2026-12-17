//! Property access by name, conversions and operators that can reach
//! objects. The interpreter's typed and cached paths go around most of
//! this.

use flint_heap::ObjRef;

use crate::builtins::xml;
use crate::names::{Atom, Mn, NsId, PUBLIC};
use crate::object::{ClassId, Func, Key, KeyKind, NativeData, Prop, Ty};
use crate::strs::AvmStr;
use crate::value::{self, Value};
use crate::{Cx, Res};

/// A name being looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PKey {
    Atom(Atom),
    Index(u32),
    /// A Dictionary key.
    Obj(ObjRef),
    /// `*`
    Any,
}

#[derive(Debug, Clone, Copy)]
pub struct Pn<'a> {
    pub key: PKey,
    pub nss: &'a [NsId],
    pub any_ns: bool,
    /// Dynamic properties match.
    pub public: bool,
    pub attr: bool,
}

const PUBLIC_SET: &[NsId] = &[PUBLIC];

impl<'a> Pn<'a> {
    pub fn public(key: PKey) -> Pn<'static> {
        Pn { key, nss: PUBLIC_SET, any_ns: false, public: true, attr: false }
    }

    pub fn of(mn: &'a Mn) -> Pn<'a> {
        let key = match mn.name {
            crate::names::MnName::Name(a) => PKey::Atom(a),
            _ => PKey::Any,
        };
        Pn::with(mn, key)
    }

    pub fn with(mn: &'a Mn, key: PKey) -> Pn<'a> {
        Pn {
            key,
            nss: mn.nss(),
            any_ns: mn.ns == crate::names::MnNs::Any,
            public: mn.public,
            attr: mn.attr,
        }
    }
}

impl Cx<'_> {
    pub fn key_of(&mut self, k: PKey) -> Key {
        match k {
            PKey::Atom(a) => {
                let s = self.avm.names.str(a);
                match s.as_index() {
                    Some(i) => Key::index(i),
                    None => Key::atom(a),
                }
            }
            PKey::Index(i) => Key::index(i),
            PKey::Obj(o) => Key::object(o),
            PKey::Any => Key::atom(Atom(0)),
        }
    }

    pub fn key_name(&self, k: PKey) -> AvmStr {
        match k {
            PKey::Atom(a) => self.avm.names.str(a).clone(),
            PKey::Index(i) => AvmStr::from(i.to_string()),
            PKey::Obj(_) => "[object]".into(),
            PKey::Any => "*".into(),
        }
    }

    /// The name `o[v]` uses.
    pub fn pkey(&mut self, o: &Value, v: &Value) -> Res<PKey> {
        Ok(match v {
            Value::Int(i) if *i >= 0 => PKey::Index(*i as u32),
            Value::Uint(u) if *u != u32::MAX => PKey::Index(*u),
            Value::Number(n) if *n >= 0.0 && *n < 4294967295.0 && n.fract() == 0.0 => PKey::Index(*n as u32),
            Value::Obj(k) => {
                if let Value::Obj(d) = o {
                    if matches!(self.avm.heap.get(*d).native, NativeData::Dict) {
                        return Ok(PKey::Obj(*k));
                    }
                }
                let s = match &self.avm.heap.get(*k).native {
                    NativeData::QName(q) => q.local.clone().unwrap_or_else(|| "*".into()),
                    _ => self.to_str(v)?,
                };
                self.str_key(&s)
            }
            v => {
                let s = self.to_str(v)?;
                self.str_key(&s)
            }
        })
    }

    fn str_key(&mut self, s: &AvmStr) -> PKey {
        match s.as_index() {
            Some(i) => PKey::Index(i),
            None => PKey::Atom(self.avm.names.intern(s)),
        }
    }

    pub fn find_trait(&self, class: ClassId, pn: &Pn) -> Option<Prop> {
        let PKey::Atom(a) = pn.key else {
            return None;
        };
        if pn.attr {
            return None;
        }
        let d = self.avm.class(class);
        if pn.any_ns { d.find_any_ns(a) } else { d.find(a, pn.nss) }
    }

    fn missing(&mut self, o: &Value, pn: &Pn, id: i32) -> crate::Avm2Error {
        let c = self.avm.class_of(o);
        let cn = self.avm.class_name(c);
        let cn = cn.strip_suffix('$').unwrap_or(&cn).to_string();
        let n = self.key_name(pn.key);
        let n = match pn.nss.first() {
            Some(ns) if !pn.public && *ns != PUBLIC && pn.nss.len() == 1 => {
                let uri = self.avm.names.ns_uri(*ns).to_string();
                if uri.is_empty() { n.to_string() } else { format!("{uri}::{n}") }
            }
            _ => n.to_string(),
        };
        match id {
            1069 => self.ref_error(1069, &format!("Property {n} not found on {cn} and there is no default value.")),
            1056 => self.ref_error(1056, &format!("Cannot create property {n} on {cn}.")),
            1074 => self.ref_error(1074, &format!("Illegal write to read-only property {n} on {cn}.")),
            1037 => self.ref_error(1037, &format!("Cannot assign to a method {n} on {cn}.")),
            1077 => self.ref_error(1077, &format!("Illegal read of write-only property {n} on {cn}.")),
            _ => self.type_error(1006, &format!("{n} is not a function.")),
        }
    }

    pub fn get_pn(&mut self, o: &Value, pn: &Pn) -> Res<Value> {
        let class = match o {
            Value::Undefined | Value::Null => return Err(self.null_error(o)),
            v => self.avm.class_of(v),
        };
        if let Value::Obj(r) = o {
            if matches!(self.avm.heap.get(*r).native, NativeData::Xml(_) | NativeData::XmlList(_)) {
                return xml::get(self, *r, pn);
            }
        }
        if let Some(p) = self.find_trait(class, pn) {
            return self.get_trait(o, class, p, pn);
        }
        self.get_dynamic_pn(o, pn)
    }

    pub fn get_trait(&mut self, o: &Value, class: ClassId, p: Prop, pn: &Pn) -> Res<Value> {
        match p {
            Prop::Slot(i) => Ok(self.slot(o, i as usize)),
            Prop::Method(d) => Ok(self.bound_method(o, d)),
            Prop::Accessor { get: Some(g), .. } => self.call_disp(o, class, g, &[]),
            Prop::Accessor { .. } => Err(self.missing(o, pn, 1077)),
        }
    }

    /// A vtable call with the receiver's class already known.
    pub fn call_disp(&mut self, o: &Value, class: ClassId, disp: u32, args: &[Value]) -> Res<Value> {
        let (func, def) = {
            let e = &self.avm.class(class).vtable[disp as usize];
            (e.func, e.def)
        };
        match func {
            Func::Native(f) => f(self, o, args),
            Func::Abc(_) => {
                let scope = std::rc::Rc::clone(&self.avm.class(def).scope);
                self.invoke(func, &scope, o, args)
            }
        }
    }

    /// Everything that is not a trait: indices, dynamic properties, the
    /// prototype chain, proxies.
    pub fn get_dynamic_pn(&mut self, o: &Value, pn: &Pn) -> Res<Value> {
        let Value::Obj(r) = o else {
            // Primitives: their prototype.
            let c = self.avm.class_of(o);
            if let (Value::Str(s), PKey::Index(i)) = (o, pn.key) {
                let _ = (s, i);
                return Err(self.missing(o, pn, 1069));
            }
            let p = self.avm.class(c).prototype;
            return match self.proto_get(p, pn) {
                Some(v) => Ok(v),
                None => Err(self.missing(o, pn, 1069)),
            };
        };
        let obj = self.avm.heap.get(*r);
        if let PKey::Index(i) = pn.key {
            let iu = i as usize;
            let len = match &obj.native {
                NativeData::Array(v) => {
                    if let Some(x) = v.get(iu) {
                        return Ok(x.clone());
                    }
                    None
                }
                NativeData::VecInt(v) => match v.v.get(iu) {
                    Some(x) => return Ok(Value::Int(*x)),
                    None => Some(v.v.len()),
                },
                NativeData::VecUint(v) => match v.v.get(iu) {
                    Some(x) => return Ok(Value::Uint(*x)),
                    None => Some(v.v.len()),
                },
                NativeData::VecNumber(v) => match v.v.get(iu) {
                    Some(x) => return Ok(Value::Number(*x)),
                    None => Some(v.v.len()),
                },
                NativeData::VecObj(v) => match v.v.get(iu) {
                    Some(x) => return Ok(x.clone()),
                    None => Some(v.v.len()),
                },
                NativeData::Bytes(b) => {
                    return Ok(b.data.get(iu).map(|x| Value::Int(*x as i32)).unwrap_or_default());
                }
                _ => None,
            };
            if let Some(n) = len {
                return Err(self.range_error(1125, &format!("The index {i} is out of range {n}.")));
            }
        }
        let (class, proto) = (obj.class, obj.proto);
        if obj.dynamic().is_some() {
            let k = match pn.key {
                PKey::Atom(a) => Key::atom(a),
                k => self.key_of(k),
            };
            if let Some(v) = self.avm.heap.get(*r).dynamic().and_then(|d| d.get(k)) {
                return Ok(v.clone());
            }
        }
        if self.avm.class(class).proxy {
            return self.proxy_call(o, "getProperty", pn, &[]);
        }
        if let Some(f) = self.native_get(*r, pn) {
            return Ok(f);
        }
        if let Some(v) = self.proto_get(proto, pn) {
            return Ok(v);
        }
        if self.avm.class(class).sealed {
            return Err(self.missing(o, pn, 1069));
        }
        Ok(Value::Undefined)
    }

    /// Lazily made members: a function's `prototype`.
    fn native_get(&mut self, r: ObjRef, pn: &Pn) -> Option<Value> {
        if pn.key == PKey::Atom(self.avm.atoms.prototype)
            && matches!(self.avm.heap.get(r).native, NativeData::Func(_))
        {
            let p = self.avm.new_object();
            let (pk, ck) = (Key::atom(self.avm.atoms.prototype), Key::atom(self.avm.atoms.constructor));
            self.avm.heap.get_mut(p).dynamic_mut().insert(ck, Value::Obj(r), None, true);
            self.avm.heap.get_mut(r).dynamic_mut().insert(pk, Value::Obj(p), None, true);
            return Some(Value::Obj(p));
        }
        // A native prototype's methods, asked for by name.
        self.proto_method(r, pn)
    }

    fn proto_method(&mut self, r: ObjRef, pn: &Pn) -> Option<Value> {
        let (NativeData::Proto(c), PKey::Atom(a)) = (&self.avm.heap.get(r).native, pn.key) else {
            return None;
        };
        let c = *c;
        let d = self.avm.class(c);
        if d.abc.is_some() {
            return None;
        }
        let Some(Prop::Method(m)) = d.find(a, &[PUBLIC]) else {
            return None;
        };
        let e = d.vtable[m as usize].clone();
        let scope = std::rc::Rc::clone(&d.scope);
        let f = self.avm.new_function(e.func, scope, None, None, e.name);
        self.avm.heap.get_mut(r).dynamic_mut().insert(Key::atom(a), Value::Obj(f), None, true);
        Some(Value::Obj(f))
    }

    pub fn proto_get(&mut self, mut p: Option<ObjRef>, pn: &Pn) -> Option<Value> {
        let k = match pn.key {
            PKey::Atom(a) => Key::atom(a),
            k => self.key_of(k),
        };
        let mut n = 0;
        while let Some(r) = p {
            let o = self.avm.heap.get(r);
            if let Some(v) = o.dynamic().and_then(|d| d.get(k)) {
                return Some(v.clone());
            }
            p = o.proto;
            if let Some(v) = self.proto_method(r, pn) {
                return Some(v);
            }
            n += 1;
            if n > 256 {
                break;
            }
        }
        None
    }

    /// Calls a `flash_proxy` method with the name first.
    pub fn proxy_call(&mut self, o: &Value, f: &str, pn: &Pn, rest: &[Value]) -> Res<Value> {
        let name = if pn.public || pn.nss.is_empty() {
            Value::Str(self.key_name(pn.key))
        } else {
            let uri = self.avm.names.ns_uri(pn.nss[0]).clone();
            let local = self.key_name(pn.key);
            xml::new_qname(self, Some(uri), local)
        };
        let mut a = vec![name];
        a.extend_from_slice(rest);
        self.proxy_method(o, f, &a)
    }

    pub fn proxy_method(&mut self, o: &Value, f: &str, a: &[Value]) -> Res<Value> {
        let n = self.avm.names.atom(f);
        let ns = [self.avm.names.proxy];
        let c = self.avm.class_of(o);
        match self.avm.class(c).find(n, &ns) {
            Some(Prop::Method(d)) => self.call_disp(o, c, d, a),
            _ => Ok(Value::Undefined),
        }
    }

    pub fn set_pn(&mut self, o: &Value, pn: &Pn, v: Value, init: bool) -> Res<()> {
        let class = match o {
            Value::Undefined | Value::Null => return Err(self.null_error(o)),
            x => self.avm.class_of(x),
        };
        if let Value::Obj(r) = o {
            if matches!(self.avm.heap.get(*r).native, NativeData::Xml(_) | NativeData::XmlList(_)) {
                return xml::set(self, *r, pn, v);
            }
        }
        if let Some(p) = self.find_trait(class, pn) {
            return self.set_trait(o, class, p, pn, v, init);
        }
        self.set_dynamic_pn(o, pn, v)
    }

    pub fn set_trait(&mut self, o: &Value, class: ClassId, p: Prop, pn: &Pn, v: Value, init: bool) -> Res<()> {
        match p {
            Prop::Slot(i) => {
                if !init && self.avm.class(class).slots[i as usize].is_const {
                    return Err(self.missing(o, pn, 1074));
                }
                let v = self.coerce_slot(class, i, v)?;
                self.set_slot(o, i as usize, v);
                Ok(())
            }
            Prop::Method(_) => Err(self.missing(o, pn, 1037)),
            Prop::Accessor { set: Some(s), .. } => self.call_disp(o, class, s, &[v]).map(|_| ()),
            Prop::Accessor { .. } => Err(self.missing(o, pn, 1074)),
        }
    }

    pub fn coerce_slot(&mut self, class: ClassId, i: u32, v: Value) -> Res<Value> {
        match self.avm.slot_type(class, i) {
            Some(t) => self.coerce(v, t),
            None if v.is_nullish() => Ok(Value::Null),
            None => Ok(v),
        }
    }

    pub fn set_dynamic_pn(&mut self, o: &Value, pn: &Pn, v: Value) -> Res<()> {
        let Value::Obj(r) = o else {
            return Err(self.missing(o, pn, 1056));
        };
        let r = *r;
        if let PKey::Index(i) = pn.key {
            let iu = i as usize;
            enum Want {
                No,
                I,
                U,
                N,
                T(Ty),
                B,
            }
            let (want, len, fixed) = match &mut self.avm.heap.get_mut(r).native {
                NativeData::Array(a) => {
                    if iu < a.len() {
                        a[iu] = v;
                        return Ok(());
                    }
                    if iu < a.len() + (1 << 22) {
                        if iu > a.len() {
                            a.resize(iu, Value::Undefined);
                        }
                        a.push(v);
                        return Ok(());
                    }
                    (Want::No, 0, false)
                }
                NativeData::VecInt(x) => (Want::I, x.v.len(), x.fixed),
                NativeData::VecUint(x) => (Want::U, x.v.len(), x.fixed),
                NativeData::VecNumber(x) => (Want::N, x.v.len(), x.fixed),
                NativeData::VecObj(x) => (Want::T(x.ty), x.v.len(), x.fixed),
                NativeData::Bytes(_) => (Want::B, usize::MAX, true),
                _ => (Want::No, 0, false),
            };
            if !matches!(want, Want::No) {
                if iu > len || (iu == len && fixed) {
                    return Err(self.range_error(1125, &format!("The index {i} is out of range {len}.")));
                }
                macro_rules! put {
                    ($v:expr, $x:expr) => {
                        if iu == $v.len() { $v.push($x) } else { $v[iu] = $x }
                    };
                }
                match want {
                    Want::T(t) => {
                        let v = self.coerce(v, t)?;
                        if let NativeData::VecObj(x) = &mut self.avm.heap.get_mut(r).native {
                            put!(x.v, v);
                        }
                    }
                    _ => {
                        let n = self.to_num(&v)?;
                        match &mut self.avm.heap.get_mut(r).native {
                            NativeData::VecInt(x) => put!(x.v, value::to_i32(n)),
                            NativeData::VecUint(x) => put!(x.v, value::to_u32(n)),
                            NativeData::VecNumber(x) => put!(x.v, n),
                            NativeData::Bytes(b) => {
                                if iu >= b.data.len() {
                                    b.data.resize(iu + 1, 0);
                                }
                                b.data[iu] = value::to_i32(n) as u8;
                            }
                            _ => {}
                        }
                    }
                }
                return Ok(());
            }
        }
        let class = self.avm.heap.get(r).class;
        if self.avm.class(class).proxy {
            return self.proxy_call(o, "setProperty", pn, &[v]).map(|_| ());
        }
        if self.avm.class(class).sealed || pn.key == PKey::Any {
            return Err(self.missing(o, pn, 1056));
        }
        let k = self.key_of(pn.key);
        let ob = if let PKey::Obj(x) = pn.key { Some(x) } else { None };
        self.avm.heap.get_mut(r).dynamic_mut().insert(k, v, ob, false);
        Ok(())
    }

    pub fn call_pn(&mut self, o: &Value, pn: &Pn, args: &[Value]) -> Res<Value> {
        let class = match o {
            Value::Undefined | Value::Null => return Err(self.null_error(o)),
            v => self.avm.class_of(v),
        };
        if let Some(p) = self.find_trait(class, pn) {
            if let Prop::Method(d) = p {
                return self.call_disp(o, class, d, args);
            }
            let f = self.get_trait(o, class, p, pn)?;
            return self.call_named(&f, o, args, pn);
        }
        self.call_dynamic_pn(o, pn, args)
    }

    pub fn call_dynamic_pn(&mut self, o: &Value, pn: &Pn, args: &[Value]) -> Res<Value> {
        if let Value::Obj(r) = o {
            let r = *r;
            match &self.avm.heap.get(r).native {
                NativeData::Xml(_) | NativeData::XmlList(_) => return xml::call_missing(self, r, pn, args),
                _ => {}
            }
            let class = self.avm.heap.get(r).class;
            if self.avm.class(class).proxy && pn.key != PKey::Atom(self.avm.atoms.to_string) {
                return self.proxy_call(o, "callProperty", pn, args);
            }
        }
        let f = self.get_dynamic_pn(o, pn)?;
        self.call_named(&f, o, args, pn)
    }

    fn call_named(&mut self, f: &Value, o: &Value, args: &[Value], pn: &Pn) -> Res<Value> {
        if let Value::Obj(r) = f {
            if matches!(self.avm.heap.get(*r).native, NativeData::Func(_) | NativeData::Class(_)) {
                return self.call_value(f, o, args);
            }
        }
        Err(self.missing(o, pn, 1006))
    }

    /// `o.name(…)` for natives calling back into scripts.
    pub fn call_public(&mut self, o: &Value, name: &str, args: &[Value]) -> Res<Value> {
        let a = self.avm.names.atom(name);
        self.call_pn(o, &Pn::public(PKey::Atom(a)), args)
    }

    pub fn get_public(&mut self, o: &Value, name: &str) -> Res<Value> {
        let a = self.avm.names.atom(name);
        self.get_pn(o, &Pn::public(PKey::Atom(a)))
    }

    pub fn set_public(&mut self, o: &Value, name: &str, v: Value) -> Res<()> {
        let a = self.avm.names.atom(name);
        self.set_pn(o, &Pn::public(PKey::Atom(a)), v, false)
    }

    /// Calls a function or class object.
    pub fn call_value(&mut self, f: &Value, this: &Value, args: &[Value]) -> Res<Value> {
        let Value::Obj(r) = f else {
            return Err(self.type_error(1006, "value is not a function."));
        };
        let (func, scope, bound) = match &self.avm.heap.get(*r).native {
            NativeData::Func(d) => (d.func, std::rc::Rc::clone(&d.scope), d.this.clone()),
            NativeData::Class(c) => {
                let c = *c;
                if self.avm.class(c).elem.is_some() {
                    return crate::builtins::vector::convert(self, c, args);
                }
                if let Some(f) = self.avm.class(c).call {
                    return f(self, this, args);
                }
                if args.len() != 1 {
                    let n = args.len();
                    return Err(self.arg_error(1112, &format!("Argument count mismatch on class coercion.  Expected 1, got {n}.")));
                }
                let t = self.avm.class_ty(c);
                return self.coerce(args[0].clone(), t);
            }
            _ => return Err(self.type_error(1006, "value is not a function.")),
        };
        let this = match (bound, this) {
            (Some(b), _) => b,
            (None, t) if t.is_nullish() => match scope.objs.first() {
                Some((g, _)) => g.clone(),
                None => Value::Null,
            },
            (None, t) => t.clone(),
        };
        self.invoke(func, &scope, &this, args)
    }

    pub fn is_callable(&self, f: &Value) -> bool {
        matches!(f, Value::Obj(r) if matches!(self.avm.heap.get(*r).native, NativeData::Func(_) | NativeData::Class(_)))
    }

    pub fn delete_pn(&mut self, o: &Value, pn: &Pn) -> Res<bool> {
        let Value::Obj(r) = o else {
            if o.is_nullish() {
                return Err(self.null_error(o));
            }
            return Ok(false);
        };
        let r = *r;
        let class = self.avm.heap.get(r).class;
        if matches!(self.avm.heap.get(r).native, NativeData::Xml(_) | NativeData::XmlList(_)) {
            return xml::delete(self, r, pn);
        }
        if self.find_trait(class, pn).is_some() {
            return Ok(false);
        }
        if let (PKey::Index(i), NativeData::Array(a)) = (pn.key, &mut self.avm.heap.get_mut(r).native) {
            if let Some(x) = a.get_mut(i as usize) {
                *x = Value::Undefined;
                return Ok(true);
            }
        }
        if self.avm.class(class).proxy {
            return Ok(self.proxy_call(o, "deleteProperty", pn, &[])?.truthy());
        }
        if self.avm.class(class).sealed {
            return Ok(false);
        }
        let k = self.key_of(pn.key);
        if self.avm.heap.get(r).ext.is_some() {
            self.avm.heap.get_mut(r).dynamic_mut().remove(k);
        }
        Ok(true)
    }

    /// `name in o`.
    pub fn has_pn(&mut self, o: &Value, pn: &Pn) -> Res<bool> {
        if o.is_nullish() {
            return Err(self.null_error(o));
        }
        if self.has_own(o, pn)? {
            return Ok(true);
        }
        let proto = match o {
            Value::Obj(r) => self.avm.heap.get(*r).proto,
            v => self.avm.class(self.avm.class_of(v)).prototype,
        };
        Ok(self.proto_get(proto, pn).is_some())
    }

    pub fn has_own(&mut self, o: &Value, pn: &Pn) -> Res<bool> {
        let class = self.avm.class_of(o);
        if let Value::Obj(r) = o {
            if matches!(self.avm.heap.get(*r).native, NativeData::Xml(_) | NativeData::XmlList(_)) {
                return xml::has(self, *r, pn);
            }
        }
        if self.find_trait(class, pn).is_some() {
            return Ok(true);
        }
        let Value::Obj(r) = o else {
            return Ok(false);
        };
        let obj = self.avm.heap.get(*r);
        if let PKey::Index(i) = pn.key {
            let n = match &obj.native {
                NativeData::Array(a) => Some(a.get(i as usize).map_or(0, |v| !matches!(v, Value::Undefined) as usize * usize::MAX)),
                NativeData::VecInt(v) => Some(v.v.len()),
                NativeData::VecUint(v) => Some(v.v.len()),
                NativeData::VecNumber(v) => Some(v.v.len()),
                NativeData::VecObj(v) => Some(v.v.len()),
                NativeData::Bytes(b) => Some(b.data.len()),
                _ => None,
            };
            if let Some(n) = n {
                if (i as usize) < n {
                    return Ok(true);
                }
                if !matches!(obj.native, NativeData::Array(_)) {
                    return Ok(false);
                }
            }
        }
        if self.avm.class(class).proxy {
            return Ok(self.proxy_call(o, "hasProperty", pn, &[])?.truthy());
        }
        let k = self.key_of(pn.key);
        Ok(self.avm.heap.get(*r).dynamic().is_some_and(|d| d.contains(k)))
    }

    // Enumeration. Positions are 1-based; 0 ends it.

    pub fn next_index(&mut self, o: &Value, from: u32) -> Res<u32> {
        let Value::Obj(r) = o else {
            return Ok(0);
        };
        let obj = self.avm.heap.get(*r);
        let from = from as usize;
        let len = match &obj.native {
            NativeData::Array(a) => a.len(),
            NativeData::VecInt(v) => v.v.len(),
            NativeData::VecUint(v) => v.v.len(),
            NativeData::VecNumber(v) => v.v.len(),
            NativeData::VecObj(v) => v.v.len(),
            NativeData::XmlList(l) => l.nodes.len(),
            NativeData::Xml(_) => 1,
            _ => 0,
        };
        if from < len {
            return Ok(from as u32 + 1);
        }
        if self.avm.class(obj.class).proxy {
            let i = self.proxy_method(o, "nextNameIndex", &[Value::Int(from as i32)])?;
            return Ok(value::to_u32(self.to_num(&i)?));
        }
        Ok(obj.dynamic().and_then(|d| d.next(from - len)).map_or(0, |i| (i + len) as u32 + 1))
    }

    fn enum_len(&self, o: ObjRef) -> usize {
        match &self.avm.heap.get(o).native {
            NativeData::Array(a) => a.len(),
            NativeData::VecInt(v) => v.v.len(),
            NativeData::VecUint(v) => v.v.len(),
            NativeData::VecNumber(v) => v.v.len(),
            NativeData::VecObj(v) => v.v.len(),
            NativeData::XmlList(l) => l.nodes.len(),
            NativeData::Xml(_) => 1,
            _ => 0,
        }
    }

    pub fn next_name(&mut self, o: &Value, i: u32) -> Res<Value> {
        let (Value::Obj(r), true) = (o, i > 0) else {
            return Ok(Value::Null);
        };
        let n = self.enum_len(*r);
        let i0 = i as usize - 1;
        if i0 < n {
            return Ok(Value::Int(i0 as i32));
        }
        let obj = self.avm.heap.get(*r);
        if self.avm.class(obj.class).proxy {
            return self.proxy_method(o, "nextName", &[Value::Int(i as i32)]);
        }
        Ok(match obj.dynamic().and_then(|d| d.at(i0 - n)) {
            Some((_, Some(ob), _)) => Value::Obj(ob),
            Some((k, None, _)) => match k.kind() {
                KeyKind::Atom(a) => Value::Str(self.avm.names.str(a).clone()),
                _ => self.avm.key_value(k),
            },
            None => Value::Null,
        })
    }

    pub fn next_value(&mut self, o: &Value, i: u32) -> Res<Value> {
        let (Value::Obj(r), true) = (o, i > 0) else {
            return Ok(Value::Undefined);
        };
        let n = self.enum_len(*r);
        let i0 = i as usize - 1;
        if i0 < n {
            if let NativeData::Xml(_) = &self.avm.heap.get(*r).native {
                return Ok(o.clone());
            }
            return self.get_pn(o, &Pn::public(PKey::Index(i0 as u32)));
        }
        let obj = self.avm.heap.get(*r);
        if self.avm.class(obj.class).proxy {
            return self.proxy_method(o, "nextValue", &[Value::Int(i as i32)]);
        }
        Ok(obj.dynamic().and_then(|d| d.at(i0 - n)).map(|e| e.2.clone()).unwrap_or_default())
    }

    // Conversions.

    pub fn to_num(&mut self, v: &Value) -> Res<f64> {
        match v {
            Value::Number(n) => Ok(*n),
            Value::Int(i) => Ok(*i as f64),
            Value::Obj(_) => {
                let p = self.to_primitive(v, false)?;
                Ok(p.prim_number())
            }
            v => Ok(v.prim_number()),
        }
    }

    pub fn to_int(&mut self, v: &Value) -> Res<i32> {
        match v {
            Value::Int(i) => Ok(*i),
            v => Ok(value::to_i32(self.to_num(v)?)),
        }
    }

    /// ToPrimitive; `string` is the hint.
    pub fn to_primitive(&mut self, v: &Value, string: bool) -> Res<Value> {
        let Value::Obj(r) = v else {
            return Ok(v.clone());
        };
        let string = string || matches!(self.avm.heap.get(*r).native, NativeData::Date(_));
        let (a, b) = (self.avm.atoms.value_of, self.avm.atoms.to_string);
        for n in if string { [b, a] } else { [a, b] } {
            let x = self.call_pn(v, &Pn::public(PKey::Atom(n)), &[])?;
            if !matches!(x, Value::Obj(_)) {
                return Ok(x);
            }
        }
        let c = self.avm.class_of(v);
        let n = self.avm.class_name(c);
        Err(self.type_error(1050, &format!("Cannot convert {n} to primitive.")))
    }

    pub fn to_str(&mut self, v: &Value) -> Res<AvmStr> {
        Ok(match v {
            Value::Str(s) => s.clone(),
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Bool(b) => if *b { "true" } else { "false" }.into(),
            Value::Int(i) => AvmStr::from(i.to_string()),
            Value::Uint(i) => AvmStr::from(i.to_string()),
            Value::Number(n) => AvmStr::from(value::number_to_string(*n)),
            Value::Obj(_) => {
                let p = self.to_primitive(v, true)?;
                return self.to_str(&p);
            }
        })
    }

    #[inline]
    pub fn coerce(&mut self, v: Value, t: Ty) -> Res<Value> {
        Ok(match t {
            Ty::Any => v,
            Ty::Void => Value::Undefined,
            Ty::Null => Value::Null,
            Ty::Int => match v {
                Value::Int(_) => v,
                v => Value::Int(value::to_i32(self.to_num(&v)?)),
            },
            Ty::Uint => match v {
                Value::Uint(_) => v,
                Value::Int(i) => Value::Uint(i as u32),
                v => Value::Uint(value::to_u32(self.to_num(&v)?)),
            },
            Ty::Number => match v {
                Value::Number(_) | Value::Int(_) | Value::Uint(_) => v,
                v => Value::Number(self.to_num(&v)?),
            },
            Ty::Boolean => Value::Bool(v.truthy()),
            Ty::String => match v {
                Value::Str(_) => v,
                Value::Undefined | Value::Null => Value::Null,
                v => Value::Str(self.to_str(&v)?),
            },
            Ty::Class(c) => {
                if let Value::Obj(o) = &v {
                    if self.avm.is_subclass(self.avm.heap.get(*o).class, c) {
                        return Ok(v);
                    }
                } else if v.is_nullish() {
                    return Ok(Value::Null);
                }
                if c == self.avm.known.object {
                    return Ok(v);
                }
                let what = match &v {
                    Value::Obj(o) => {
                        let n = self.avm.class_name(self.avm.heap.get(*o).class);
                        format!("{n}@{:x}", 0x1000_0000 + o.index() * 16 + 1)
                    }
                    Value::Str(s) => format!("\"{s}\""),
                    v => self.to_str(v)?.to_string(),
                };
                let to = self.avm.ty_name(t);
                return Err(self.type_error(1034, &format!("Type Coercion failed: cannot convert {what} to {to}.")));
            }
        })
    }

    pub fn type_of(&self, v: &Value) -> &'static str {
        match v {
            Value::Undefined => "undefined",
            Value::Null => "object",
            Value::Bool(_) => "boolean",
            Value::Int(_) | Value::Uint(_) | Value::Number(_) => "number",
            Value::Str(_) => "string",
            Value::Obj(o) => match self.avm.heap.get(*o).native {
                NativeData::Func(_) => "function",
                NativeData::Xml(_) | NativeData::XmlList(_) => "xml",
                _ => "object",
            },
        }
    }

    pub fn strict_eq(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Obj(x), Value::Obj(y)) => {
                x == y
                    || match (&self.avm.heap.get(*x).native, &self.avm.heap.get(*y).native) {
                        (NativeData::Xml(p), NativeData::Xml(q)) => xml::same(p, q),
                        _ => false,
                    }
            }
            (a, b) => match (a.num(), b.num()) {
                (Some(x), Some(y)) => x == y,
                _ => false,
            },
        }
    }

    pub fn loose_eq(&mut self, a: &Value, b: &Value) -> Res<bool> {
        Ok(match (a, b) {
            (Value::Str(x), Value::Str(y)) => x == y,
            (Value::Obj(x), Value::Obj(y)) if x == y => true,
            (Value::Obj(x), _) if self.is_xml(*x) => return xml::eq(self, a, b),
            (_, Value::Obj(y)) if self.is_xml(*y) => return xml::eq(self, b, a),
            (a, b) if a.is_nullish() || b.is_nullish() => a.is_nullish() && b.is_nullish(),
            (Value::Obj(x), Value::Obj(y)) => match (&self.avm.heap.get(*x).native, &self.avm.heap.get(*y).native) {
                (NativeData::QName(p), NativeData::QName(q)) => p.uri == q.uri && p.local == q.local,
                (NativeData::Namespace(p), NativeData::Namespace(q)) => p.uri == q.uri,
                _ => false,
            },
            (Value::Obj(_), _) => {
                let p = self.to_primitive(a, false)?;
                return self.loose_eq(&p, b);
            }
            (_, Value::Obj(_)) => {
                let p = self.to_primitive(b, false)?;
                return self.loose_eq(a, &p);
            }
            (a, b) => a.prim_number() == b.prim_number(),
        })
    }

    #[inline(always)]
    pub(crate) fn is_xml(&self, o: ObjRef) -> bool {
        matches!(self.avm.heap.get(o).native, NativeData::Xml(_) | NativeData::XmlList(_))
    }

    /// `a < b`, or `None` when either is NaN.
    pub fn less(&mut self, a: &Value, b: &Value) -> Res<Option<bool>> {
        if let (Some(x), Some(y)) = (a.num(), b.num()) {
            return Ok(x.partial_cmp(&y).map(|o| o.is_lt()));
        }
        let p = self.to_primitive(a, false)?;
        let q = self.to_primitive(b, false)?;
        if let (Value::Str(x), Value::Str(y)) = (&p, &q) {
            return Ok(Some(x.cmp_units(y).is_lt()));
        }
        Ok(p.prim_number().partial_cmp(&q.prim_number()).map(|o| o.is_lt()))
    }

    pub fn add(&mut self, a: &Value, b: &Value) -> Res<Value> {
        if let (Some(x), Some(y)) = (a.num(), b.num()) {
            return Ok(Value::Number(x + y));
        }
        if let (Value::Str(x), Value::Str(y)) = (a, b) {
            return Ok(Value::Str(x.concat(y)));
        }
        if let (Value::Obj(x), Value::Obj(y)) = (a, b) {
            if self.is_xml(*x) && self.is_xml(*y) {
                return xml::concat(self, *x, *y);
            }
        }
        let p = self.to_primitive(a, false)?;
        let q = self.to_primitive(b, false)?;
        if matches!(p, Value::Str(_)) || matches!(q, Value::Str(_)) {
            let x = self.to_str(&p)?;
            return Ok(Value::Str(x.concat(&self.to_str(&q)?)));
        }
        Ok(Value::Number(p.prim_number() + q.prim_number()))
    }

    pub fn instance_of(&mut self, v: &Value, t: &Value) -> Res<bool> {
        let Value::Obj(tr) = t else {
            return Err(self.type_error(1040, "The right-hand side of instanceof must be a class or function."));
        };
        let proto = match &self.avm.heap.get(*tr).native {
            NativeData::Class(c) => {
                let c = *c;
                if !matches!(v, Value::Obj(_)) {
                    let t = self.avm.class_ty(c);
                    return Ok(self.avm.is_type(v, t));
                }
                self.avm.class(c).prototype
            }
            NativeData::Func(_) => self.get_public(t, "prototype")?.obj(),
            _ => return Err(self.type_error(1040, "The right-hand side of instanceof must be a class or function.")),
        };
        let mut p = match v {
            Value::Obj(o) => self.avm.heap.get(*o).proto,
            _ => None,
        };
        while let Some(x) = p {
            if Some(x) == proto {
                return Ok(true);
            }
            p = self.avm.heap.get(x).proto;
        }
        Ok(false)
    }

    // Construction.

    /// `new f(…)`.
    pub fn construct(&mut self, f: &Value, args: &[Value]) -> Res<Value> {
        let Value::Obj(r) = f else {
            return Err(if f.is_nullish() {
                self.null_error(f)
            } else {
                self.type_error(1007, "Instantiation attempted on a non-constructor.")
            });
        };
        match &self.avm.heap.get(*r).native {
            NativeData::Class(c) => {
                let c = *c;
                self.construct_class(c, args)
            }
            NativeData::Func(d) if d.this.is_none() => {
                let (func, scope) = (d.func, std::rc::Rc::clone(&d.scope));
                let proto = self.get_public(f, "prototype")?.obj();
                let o = self.avm.new_object();
                if proto.is_some() {
                    self.avm.heap.get_mut(o).proto = proto;
                }
                let this = Value::Obj(o);
                let v = self.invoke(func, &scope, &this, args)?;
                Ok(if matches!(v, Value::Obj(_)) { v } else { this })
            }
            NativeData::Func(_) => Err(self.type_error(1064, "Cannot call method as constructor.")),
            _ => Err(self.type_error(1007, "Instantiation attempted on a non-constructor.")),
        }
    }

    /// The object before its constructor has run.
    pub fn allocate(&mut self, c: ClassId) -> Res<Value> {
        if self.avm.class(c).interface {
            let n = self.avm.class_name(c);
            return Err(self.error("VerifyError", 1001, &format!("The method {n} is not implemented.")));
        }
        let native = match self.avm.class(c).alloc {
            Some(a) => a(self, c)?,
            None => NativeData::None,
        };
        let id = match &native {
            NativeData::Display(id) => Some(*id),
            _ => None,
        };
        let o = self.avm.alloc(c, native);
        if let Some(id) = id {
            self.host.allocated(o, id);
        }
        Ok(Value::Obj(o))
    }

    pub fn construct_class(&mut self, c: ClassId, args: &[Value]) -> Res<Value> {
        if let Some(f) = self.avm.class(c).construct {
            return f(self, &Value::Null, args);
        }
        let o = self.allocate(c)?;
        self.avm.roots.push(match &o {
            Value::Obj(r) => *r,
            _ => return Ok(o),
        });
        let r = self.run_ctor(c, &o, args);
        self.avm.roots.pop();
        r.map(|_| o)
    }

    /// Runs a class's constructor on an object.
    pub fn run_ctor(&mut self, c: ClassId, o: &Value, args: &[Value]) -> Res<()> {
        let Some(e) = self.avm.class(c).ctor.clone() else {
            return Ok(());
        };
        let scope = std::rc::Rc::clone(&self.avm.class(e.def).scope);
        self.invoke(e.func, &scope, o, args).map(|_| ())
    }
}

/// The `is` test natives use on argument objects.
pub fn native<'a>(cx: &'a Cx, v: &Value) -> Option<&'a NativeData> {
    v.obj().map(|o| &cx.avm.heap.get(o).native)
}

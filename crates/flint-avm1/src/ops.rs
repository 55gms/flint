//! Property access, calls and conversions that may run scripts (getters,
//! setters, valueOf/toString). They re-enter the interpreter through
//! `Avm1::call`, which nests at most `MAX_REENTRY` deep.

use std::rc::Rc;

use flint_heap::{Atom, ObjRef};

use crate::object::{DONT_DELETE, DONT_ENUM, Func, Kind, Native, NativeFn, Object, Prop, READ_ONLY};
use crate::value::{AvmStr, Value, f64_to_string, to_i32};
use crate::{Avm1, Avm1Error, Avm1Host, ClipProp, DisplayId, DisplayKind, Res};

/// The longest array kept as a list; higher indices are plain properties.
pub const MAX_ARRAY: usize = 1 << 24;

/// A canonical array index ("0", "12", not "01" or "-1").
pub fn parse_index(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 10 || (b.len() > 1 && b[0] == b'0') || !b.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let v: u64 = s.parse().ok()?;
    (v < MAX_ARRAY as u64).then_some(v as usize)
}

impl Avm1 {
    // ---- allocation ----

    pub fn alloc(&mut self, proto: Option<ObjRef>, kind: Kind) -> ObjRef {
        self.heap.alloc(Object::new(proto, kind))
    }

    pub fn new_object(&mut self) -> ObjRef {
        let p = self.protos.object;
        self.alloc(Some(p), Kind::Plain)
    }

    pub fn new_array(&mut self, v: Vec<Value>) -> ObjRef {
        let p = self.protos.array;
        self.alloc(Some(p), Kind::Array(v))
    }

    pub fn new_native(&mut self, f: NativeFn) -> ObjRef {
        let p = self.protos.function;
        self.alloc(Some(p), Kind::Function(Func::Native { call: f, construct: None }))
    }

    /// A native constructor with a fresh prototype object (proto `proto_of`).
    pub fn new_class(&mut self, call: NativeFn, construct: Option<NativeFn>, proto: ObjRef) -> ObjRef {
        let fp = self.protos.function;
        let ctor = self.alloc(Some(fp), Kind::Function(Func::Native { call, construct }));
        self.define(ctor, "prototype", Value::Object(proto), DONT_ENUM | DONT_DELETE);
        self.define(proto, "constructor", Value::Object(ctor), DONT_ENUM | DONT_DELETE);
        ctor
    }

    /// Defines an own property directly (no setters, no watchers).
    pub fn define(&mut self, obj: ObjRef, name: &str, v: Value, flags: u8) {
        let a = self.atoms.intern(name);
        self.define_atom(obj, a, v, flags);
    }

    pub fn define_atom(&mut self, obj: ObjRef, a: Atom, v: Value, flags: u8) {
        let Avm1 { heap, shapes, atoms, .. } = self;
        let o = heap.get_mut(obj);
        if let Some(i) = o.props.find(shapes, atoms, a, false) {
            if let Some(p) = o.props.slot_mut(i) {
                p.value = v;
                p.flags = flags;
                p.accessor = None;
            }
        } else {
            o.props.add(shapes, atoms, a, Prop::new(v, flags));
        }
    }

    pub fn define_fn(&mut self, obj: ObjRef, name: &str, f: NativeFn) -> ObjRef {
        let fo = self.new_native(f);
        self.define(obj, name, Value::Object(fo), DONT_ENUM);
        fo
    }

    /// A native getter/setter pair (setter optional).
    pub fn define_accessor(&mut self, obj: ObjRef, name: &str, get: NativeFn, set: Option<NativeFn>) {
        let g = self.new_native(get);
        let s = set.map(|s| Value::Object(self.new_native(s))).unwrap_or(Value::Undefined);
        let a = self.atoms.intern(name);
        let Avm1 { heap, shapes, atoms, .. } = self;
        let o = heap.get_mut(obj);
        let prop = Prop { value: Value::Undefined, flags: DONT_ENUM | DONT_DELETE, accessor: Some(Box::new((Value::Object(g), s))) };
        if let Some(i) = o.props.find(shapes, atoms, a, false) {
            if let Some(p) = o.props.slot_mut(i) {
                *p = prop;
            }
        } else {
            o.props.add(shapes, atoms, a, prop);
        }
    }

    pub fn obj(&self, r: ObjRef) -> &Object {
        self.heap.get(r)
    }

    pub fn obj_mut(&mut self, r: ObjRef) -> &mut Object {
        self.heap.get_mut(r)
    }

    pub fn is_function(&self, v: &Value) -> bool {
        matches!(v, Value::Object(o) if self.heap.get(*o).is_function())
    }

    // ---- display objects ----

    /// The script object of a display object (created on first use, with
    /// the prototype its kind or registered class gives).
    pub fn clip_object(&mut self, host: &mut dyn Avm1Host, d: DisplayId) -> ObjRef {
        if let Some(o) = self.clip_objects.get(&d) {
            return *o;
        }
        let proto = match host.display_kind(d) {
            DisplayKind::Button => self.protos.button,
            DisplayKind::Text => self.protos.textfield,
            _ => {
                let reg = host.symbol_name(d).and_then(|n| self.registered_class(&n, host.version_of(d)));
                match reg {
                    Some(c) => {
                        let pa = self.names.prototype;
                        match self.get_own_raw(c, pa) {
                            Some(Value::Object(p)) => p,
                            _ => self.protos.movieclip,
                        }
                    }
                    None => self.protos.movieclip,
                }
            }
        };
        let o = self.alloc(Some(proto), Kind::Clip(d));
        self.clip_objects.insert(d, o);
        o
    }

    pub fn registered_class(&self, name: &str, version: u8) -> Option<ObjRef> {
        if let Some(c) = self.registered.get(name) {
            return Some(*c);
        }
        if version <= 6 {
            return self.registered.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| *v);
        }
        None
    }

    /// The display object an object stands for, if it is alive.
    pub fn clip_of(&self, host: &dyn Avm1Host, v: &Value) -> Option<DisplayId> {
        match v {
            Value::Object(o) => match &self.heap.get(*o).kind {
                Kind::Clip(d) if host.alive(*d) => Some(*d),
                Kind::Super { this, .. } => self.clip_of(host, this),
                _ => None,
            },
            _ => None,
        }
    }

    /// A clip object's display object, alive or not.
    pub fn clip_id(&self, o: ObjRef) -> Option<DisplayId> {
        match &self.heap.get(o).kind {
            Kind::Clip(d) => Some(*d),
            _ => None,
        }
    }

    pub fn clip_value(&mut self, host: &mut dyn Avm1Host, d: Option<DisplayId>) -> Value {
        match d {
            Some(d) => Value::Object(self.clip_object(host, d)),
            None => Value::Undefined,
        }
    }

    // ---- properties ----

    /// An own plain property by name (no getters, case-sensitive).
    pub fn get_own(&mut self, obj: ObjRef, name: &str) -> Option<Value> {
        let a = self.atoms.intern(name);
        self.get_own_raw(obj, a)
    }

    fn get_own_raw(&self, obj: ObjRef, a: Atom) -> Option<Value> {
        let o = self.heap.get(obj);
        o.props.get(&self.shapes, &self.atoms, a, false).map(|p| p.value.clone())
    }

    /// The display-object part of a lookup on a clip: path properties,
    /// children by name, then `_x`-style properties.
    fn clip_get(&mut self, host: &mut dyn Avm1Host, d: DisplayId, a: Atom) -> Option<Value> {
        let s = self.atoms.rc(a).clone();
        let ci = self.ci();
        if s.starts_with('_') {
            let eq = |t: &str| if ci { s.eq_ignore_ascii_case(t) } else { &*s == t };
            if eq("_root") {
                let r = root_of(host, d);
                return Some(Value::Object(self.clip_object(host, r)));
            }
            if eq("_parent") {
                return Some(match host.parent(d) {
                    Some(p) => Value::Object(self.clip_object(host, p)),
                    None => Value::Undefined,
                });
            }
            if self.version >= 6 && eq("_global") {
                return Some(Value::Object(self.global));
            }
            if s.len() > 6 && (if ci { s.as_bytes()[..6].eq_ignore_ascii_case(b"_level") } else { s.starts_with("_level") }) {
                let n: i32 = s[6..].parse().unwrap_or(0);
                return Some(match host.level(n) {
                    Some(l) => Value::Object(self.clip_object(host, l)),
                    None => Value::Undefined,
                });
            }
        }
        if host.display_kind(d) == DisplayKind::Text {
            if let Some(p) = crate::TextProp::from_name(&s, ci) {
                return Some(host.text_get(d, p));
            }
        }
        if let Some(c) = host.child_by_name(d, &s, !ci) {
            return Some(Value::Object(self.clip_object(host, c)));
        }
        if s.starts_with('_') {
            if let Some(p) = ClipProp::from_name(&s) {
                if host.display_kind(d) != DisplayKind::Other {
                    return Some(host.get_clip_prop(d, p));
                }
            }
        }
        None
    }

    /// Looks `a` up on `obj` and its prototypes; `None` if absent.
    pub fn get_opt(&mut self, host: &mut dyn Avm1Host, obj: ObjRef, a: Atom, this: &Value) -> Res<Option<Value>> {
        if a == self.names.proto {
            return Ok(Some(self.heap.get(obj).proto.map(Value::Object).unwrap_or(Value::Undefined)));
        }
        let ci = self.ci();
        let mut cur = obj;
        let mut first = true;
        for _ in 0..256 {
            let o = self.heap.get(cur);
            // Virtual own properties first.
            match &o.kind {
                Kind::Array(v) if a == self.names.length => return Ok(Some(Value::Number(v.len() as f64))),
                Kind::Array(v) => {
                    if let Some(i) = parse_index(self.atoms.str(a)) {
                        if i < v.len() {
                            return Ok(Some(v[i].clone()));
                        }
                    }
                }
                Kind::Boxed(Value::String(s)) if a == self.names.length => {
                    return Ok(Some(Value::Number(s.encode_utf16().count() as f64)));
                }
                Kind::Super { proto, .. } if first => {
                    // Lookups on `super` start at its prototype.
                    let Some(p) = *proto else {
                        return Ok(None);
                    };
                    cur = p;
                    first = false;
                    continue;
                }
                _ => {}
            }
            if let Some(i) = o.props.find(&self.shapes, &self.atoms, a, ci) {
                let p = o.props.slot(i).unwrap();
                if let Some(acc) = &p.accessor {
                    let g = acc.0.clone();
                    if self.is_function(&g) {
                        return self.call(host, g, this.clone(), &[]).map(Some);
                    }
                    return Ok(Some(Value::Undefined));
                }
                return Ok(Some(p.value.clone()));
            }
            let proto = o.proto;
            let clip = if let Kind::Clip(d) = o.kind { Some(d) } else { None };
            if first {
                if let Some(d) = clip {
                    if host.alive(d) {
                        if let Some(v) = self.clip_get(host, d, a) {
                            return Ok(Some(v));
                        }
                    }
                }
            }
            first = false;
            match proto {
                Some(p) => cur = p,
                None => break,
            }
        }
        Ok(None)
    }

    pub fn get(&mut self, host: &mut dyn Avm1Host, obj: ObjRef, a: Atom) -> Res<Value> {
        let this = Value::Object(obj);
        Ok(self.get_opt(host, obj, a, &this)?.unwrap_or(Value::Undefined))
    }

    pub fn get_str(&mut self, host: &mut dyn Avm1Host, obj: ObjRef, name: &str) -> Res<Value> {
        let a = self.atoms.intern(name);
        self.get(host, obj, a)
    }

    pub fn has_property(&mut self, host: &mut dyn Avm1Host, obj: ObjRef, a: Atom) -> bool {
        if a == self.names.proto {
            return true;
        }
        let ci = self.ci();
        let mut cur = obj;
        let mut first = true;
        for _ in 0..256 {
            let o = self.heap.get(cur);
            match &o.kind {
                Kind::Array(v) => {
                    if a == self.names.length {
                        return true;
                    }
                    if let Some(i) = parse_index(self.atoms.str(a)) {
                        if i < v.len() {
                            return true;
                        }
                    }
                }
                Kind::Boxed(Value::String(_)) if a == self.names.length => return true,
                _ => {}
            }
            if o.props.find(&self.shapes, &self.atoms, a, ci).is_some() {
                return true;
            }
            let proto = o.proto;
            let clip = if let Kind::Clip(d) = o.kind { Some(d) } else { None };
            if first {
                if let Some(d) = clip {
                    if host.alive(d) && self.clip_get(host, d, a).is_some() {
                        return true;
                    }
                }
            }
            first = false;
            match proto {
                Some(p) => cur = p,
                None => break,
            }
        }
        false
    }

    pub fn has_own(&self, obj: ObjRef, a: Atom) -> bool {
        let o = self.heap.get(obj);
        if let Kind::Array(v) = &o.kind {
            if let Some(i) = parse_index(self.atoms.str(a)) {
                return i < v.len();
            }
        }
        o.props.find(&self.shapes, &self.atoms, a, self.ci()).is_some()
    }

    /// Sets a property: display properties on clips, array elements,
    /// watchers, setters (own or inherited), else a plain own property.
    pub fn set(&mut self, host: &mut dyn Avm1Host, obj: ObjRef, a: Atom, mut v: Value) -> Res<()> {
        if a == self.names.proto {
            let p = v.as_object();
            self.heap.get_mut(obj).proto = p;
            return Ok(());
        }
        let ci = self.ci();
        match &self.heap.get(obj).kind {
            Kind::Array(_) => {
                if a == self.names.length {
                    let n = self.to_number(host, &v)?;
                    let n = (to_i32(n).max(0) as usize).min(MAX_ARRAY);
                    if let Kind::Array(arr) = &mut self.heap.get_mut(obj).kind {
                        arr.resize(n, Value::Undefined);
                    }
                    return Ok(());
                }
                if let Some(i) = parse_index(self.atoms.str(a)) {
                    if let Kind::Array(arr) = &mut self.heap.get_mut(obj).kind {
                        if i >= arr.len() {
                            arr.resize(i + 1, Value::Undefined);
                        }
                        arr[i] = v;
                    }
                    return Ok(());
                }
            }
            Kind::Clip(d) => {
                let d = *d;
                if host.alive(d) && !self.has_own(obj, a) && host.display_kind(d) == DisplayKind::Text {
                    if let Some(p) = crate::TextProp::from_name(self.atoms.str(a), ci) {
                        if !p.read_only() {
                            let v = self.text_value(host, p, &v)?;
                            host.text_set(d, p, v);
                        }
                        return Ok(());
                    }
                }
                if host.alive(d) && !self.has_own(obj, a) {
                    if let Some(p) = ClipProp::from_name(self.atoms.str(a)) {
                        if host.display_kind(d) != DisplayKind::Other {
                            self.set_clip_prop(host, d, p, &v)?;
                            return Ok(());
                        }
                    }
                }
            }
            Kind::Super { .. } => return Ok(()),
            _ => {}
        }
        // Watchers.
        if !self.heap.get(obj).watchers.is_empty() {
            let w = self.heap.get(obj).watchers.iter().find(|(n, _, _)| *n == a || (ci && self.atoms.fold(*n) == self.atoms.fold(a))).cloned();
            if let Some((_, cb, ud)) = w {
                let old = self.get(host, obj, a)?;
                let name = Value::String(self.atom_str(a));
                v = self.call(host, cb, Value::Object(obj), &[name, old, v, ud])?;
            }
        }
        // Own property.
        let found = {
            let o = self.heap.get(obj);
            o.props.find(&self.shapes, &self.atoms, a, ci).map(|i| {
                let p = o.props.slot(i).unwrap();
                (i, p.accessor.as_ref().map(|a| a.1.clone()), p.flags)
            })
        };
        if let Some((i, setter, flags)) = found {
            if let Some(s) = setter {
                if self.is_function(&s) {
                    self.call(host, s, Value::Object(obj), &[v])?;
                }
                return Ok(());
            }
            if flags & READ_ONLY != 0 {
                return Ok(());
            }
            if let Some(p) = self.heap.get_mut(obj).props.slot_mut(i) {
                p.value = v;
            }
            return Ok(());
        }
        // An inherited setter.
        let mut cur = self.heap.get(obj).proto;
        for _ in 0..256 {
            let Some(c) = cur else {
                break;
            };
            let o = self.heap.get(c);
            if let Some(i) = o.props.find(&self.shapes, &self.atoms, a, ci) {
                let p = o.props.slot(i).unwrap();
                if let Some(acc) = &p.accessor {
                    let s = acc.1.clone();
                    if self.is_function(&s) {
                        self.call(host, s, Value::Object(obj), &[v])?;
                    }
                    return Ok(());
                }
                break;
            }
            cur = o.proto;
        }
        let Avm1 { heap, shapes, atoms, .. } = self;
        heap.get_mut(obj).props.add(shapes, atoms, a, Prop::new(v, 0));
        Ok(())
    }

    pub fn set_str(&mut self, host: &mut dyn Avm1Host, obj: ObjRef, name: &str, v: Value) -> Res<()> {
        let a = self.atoms.intern(name);
        self.set(host, obj, a, v)
    }

    /// A value set on a text field property, converted to the type the
    /// host expects: strings, numbers or booleans (autoSize: a string).
    fn text_value(&mut self, host: &mut dyn Avm1Host, p: crate::TextProp, v: &Value) -> Res<Value> {
        use crate::TextProp::*;
        Ok(match p {
            Text | HtmlText | Type => Value::from(self.to_string(host, v)?.to_string()),
            Variable | Restrict => match v {
                Value::Undefined | Value::Null => Value::Null,
                _ => {
                    let s = self.to_string(host, v)?.to_string();
                    if s.is_empty() { Value::Null } else { Value::from(s) }
                }
            },
            AutoSize => match v {
                Value::Bool(true) => Value::str("left"),
                Value::Bool(false) | Value::Undefined | Value::Null => Value::str("none"),
                _ => {
                    let s = self.to_string(host, v)?.to_ascii_lowercase();
                    Value::from(match s.as_str() {
                        "left" | "right" | "center" => s,
                        "true" => "left".to_string(),
                        _ => "none".to_string(),
                    })
                }
            },
            TextColor | BorderColor | BackgroundColor | Scroll | HScroll | MaxChars => Value::Number(self.to_number(host, v)?),
            _ => Value::Bool(v.as_bool(self.version)),
        })
    }

    pub fn set_clip_prop(&mut self, host: &mut dyn Avm1Host, d: DisplayId, p: ClipProp, v: &Value) -> Res<()> {
        if p.read_only() {
            return Ok(());
        }
        let hv = match p {
            ClipProp::Name | ClipProp::Quality => Value::String(self.to_string(host, v)?),
            ClipProp::Visible => {
                // _visible = "0" is false in every version.
                let b = match v {
                    Value::String(s) => {
                        let n = self.to_number(host, v)?;
                        if n.is_nan() { !s.is_empty() } else { n != 0.0 }
                    }
                    _ => v.as_bool(self.version),
                };
                Value::Bool(b)
            }
            _ => {
                let n = self.to_number(host, v)?;
                // NaN and undefined leave the property unchanged.
                if n.is_nan() || matches!(v, Value::Undefined) {
                    return Ok(());
                }
                Value::Number(n)
            }
        };
        host.set_clip_prop(d, p, hv);
        Ok(())
    }

    /// Deletes an own property; false if it is DontDelete or absent.
    pub fn delete(&mut self, obj: ObjRef, a: Atom) -> bool {
        let ci = self.ci();
        let Avm1 { heap, shapes, atoms, .. } = self;
        let o = heap.get_mut(obj);
        if let Kind::Array(v) = &mut o.kind {
            if let Some(i) = parse_index(atoms.str(a)) {
                if i < v.len() {
                    v[i] = Value::Undefined;
                    return true;
                }
            }
        }
        match o.props.find(shapes, atoms, a, ci) {
            Some(i) => {
                if o.props.slot(i).is_some_and(|p| p.flags & DONT_DELETE != 0) {
                    return false;
                }
                o.props.remove_slot(shapes, atoms, i);
                true
            }
            None => false,
        }
    }

    /// Enumerable names of the object and its prototypes (for..in), in
    /// insertion order; clip children follow the own properties.
    pub fn keys(&mut self, host: &mut dyn Avm1Host, obj: ObjRef) -> Vec<AvmStr> {
        let mut out: Vec<AvmStr> = Vec::new();
        let mut seen: std::collections::HashSet<Atom> = std::collections::HashSet::new();
        let mut cur = Some(obj);
        let mut first = true;
        let ci = self.ci();
        for _ in 0..256 {
            let Some(c) = cur else {
                break;
            };
            let o = self.heap.get(c);
            if let Kind::Array(v) = &o.kind {
                for i in 0..v.len() {
                    let s: AvmStr = Rc::from(i.to_string());
                    out.push(s);
                }
            }
            for (k, i) in o.props.entries(&self.shapes) {
                let key = if ci { self.atoms.fold(k) } else { k };
                if !seen.insert(key) {
                    continue;
                }
                if o.props.slot(i).is_some_and(|p| p.flags & DONT_ENUM == 0) {
                    out.push(self.atoms.rc(k).clone());
                }
            }
            if first {
                if let Kind::Clip(d) = o.kind {
                    if host.alive(d) {
                        for n in host.child_names(d) {
                            out.push(Rc::from(n));
                        }
                    }
                }
            }
            first = false;
            cur = o.proto;
        }
        out
    }

    // ---- values ----

    /// A member of any value: primitives look up their wrapper's prototype.
    pub fn get_member(&mut self, host: &mut dyn Avm1Host, target: &Value, a: Atom) -> Res<Value> {
        match target {
            Value::Object(o) => {
                let o = *o;
                if let Kind::Super { this, .. } = &self.heap.get(o).kind {
                    let this = this.clone();
                    return Ok(self.get_opt(host, o, a, &this)?.unwrap_or(Value::Undefined));
                }
                Ok(self.get_opt(host, o, a, target)?.unwrap_or(Value::Undefined))
            }
            Value::String(s) => {
                if a == self.names.length {
                    return Ok(Value::Number(s.encode_utf16().count() as f64));
                }
                let p = self.protos.string;
                Ok(self.get_opt(host, p, a, target)?.unwrap_or(Value::Undefined))
            }
            Value::Number(_) => {
                let p = self.protos.number;
                Ok(self.get_opt(host, p, a, target)?.unwrap_or(Value::Undefined))
            }
            Value::Bool(_) => {
                let p = self.protos.boolean;
                Ok(self.get_opt(host, p, a, target)?.unwrap_or(Value::Undefined))
            }
            _ => Ok(Value::Undefined),
        }
    }

    /// Wraps primitives (String, Number, Boolean); null and undefined give
    /// None.
    pub fn to_object(&mut self, v: &Value) -> Option<ObjRef> {
        match v {
            Value::Object(o) => Some(*o),
            Value::String(_) => {
                let p = self.protos.string;
                Some(self.alloc(Some(p), Kind::Boxed(v.clone())))
            }
            Value::Number(_) => {
                let p = self.protos.number;
                Some(self.alloc(Some(p), Kind::Boxed(v.clone())))
            }
            Value::Bool(_) => {
                let p = self.protos.boolean;
                Some(self.alloc(Some(p), Kind::Boxed(v.clone())))
            }
            _ => None,
        }
    }

    pub fn type_of(&self, v: &Value) -> &'static str {
        match v {
            Value::Undefined => "undefined",
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Object(o) => match &self.heap.get(*o).kind {
                Kind::Function(_) => "function",
                Kind::Clip(_) => "movieclip",
                _ => "object",
            },
        }
    }

    /// ToPrimitive with the number hint: valueOf (clips stay objects).
    pub fn value_of(&mut self, host: &mut dyn Avm1Host, v: &Value) -> Res<Value> {
        match v {
            Value::Object(o) => {
                let o = *o;
                match &self.heap.get(o).kind {
                    Kind::Clip(_) => Ok(v.clone()),
                    Kind::Boxed(b) => Ok(b.clone()),
                    Kind::Date(t) => Ok(Value::Number(*t)),
                    _ => {
                        let n = self.names.value_of;
                        let f = self.get(host, o, n)?;
                        if self.is_function(&f) { self.call(host, f, v.clone(), &[]) } else { Ok(Value::Undefined) }
                    }
                }
            }
            _ => Ok(v.clone()),
        }
    }

    pub fn to_number(&mut self, host: &mut dyn Avm1Host, v: &Value) -> Res<f64> {
        Ok(match v {
            Value::Number(n) => *n,
            Value::Object(o) => {
                if self.version < 5 {
                    return Ok(0.0);
                }
                if let Kind::Clip(_) = self.heap.get(*o).kind {
                    return Ok(f64::NAN);
                }
                let p = self.value_of(host, v)?;
                if let Value::Object(_) = p { f64::NAN } else { p.primitive_number(self.version) }
            }
            _ => v.primitive_number(self.version),
        })
    }

    pub fn to_string(&mut self, host: &mut dyn Avm1Host, v: &Value) -> Res<AvmStr> {
        Ok(match v {
            Value::String(s) => s.clone(),
            Value::Undefined => {
                if self.version < 7 { Rc::from("") } else { Rc::from("undefined") }
            }
            Value::Null => Rc::from("null"),
            Value::Bool(b) => {
                if self.version < 5 {
                    Rc::from(if *b { "1" } else { "0" })
                } else {
                    Rc::from(if *b { "true" } else { "false" })
                }
            }
            Value::Number(n) => Rc::from(f64_to_string(*n)),
            Value::Object(o) => {
                let o = *o;
                match &self.heap.get(o).kind {
                    Kind::Boxed(Value::String(s)) => return Ok(s.clone()),
                    Kind::Clip(d) => {
                        let d = *d;
                        if host.alive(d) {
                            return Ok(Rc::from(host.path(d)));
                        }
                        return Ok(Rc::from(""));
                    }
                    _ => {}
                }
                let n = self.names.to_string;
                let f = self.get(host, o, n)?;
                let r = if self.is_function(&f) { self.call(host, f, v.clone(), &[])? } else { Value::Undefined };
                match r {
                    Value::String(s) => s,
                    _ => {
                        if self.heap.get(o).is_function() {
                            Rc::from("[type Function]")
                        } else {
                            Rc::from("[type Object]")
                        }
                    }
                }
            }
        })
    }

    pub fn to_i32(&mut self, host: &mut dyn Avm1Host, v: &Value) -> Res<i32> {
        Ok(to_i32(self.to_number(host, v)?))
    }

    /// Add2's ToPrimitive: valueOf, except Dates (SWF6+) use toString.
    pub fn to_primitive(&mut self, host: &mut dyn Avm1Host, v: &Value) -> Res<Value> {
        let Value::Object(o) = v else {
            return Ok(v.clone());
        };
        let o = *o;
        let r = match &self.heap.get(o).kind {
            Kind::Date(_) if self.version > 5 => Value::String(self.to_string(host, v)?),
            Kind::Clip(_) => return Ok(Value::String(self.to_string(host, v)?)),
            _ => self.value_of(host, v)?,
        };
        Ok(if r.is_primitive() { r } else { v.clone() })
    }

    /// Abstract equality (Equals2).
    pub fn loose_eq(&mut self, host: &mut dyn Avm1Host, a: &Value, b: &Value) -> Res<bool> {
        Ok(match (a, b) {
            (Value::Undefined | Value::Null, Value::Undefined | Value::Null) => true,
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::String(x), Value::String(y)) => x == y,
            (Value::Object(x), Value::Object(y)) => x == y || self.same_clip(host, *x, *y),
            (Value::Number(x), Value::Number(y)) => x == y || (x.is_nan() && y.is_nan()),
            (Value::Bool(x), o) | (o, Value::Bool(x)) => {
                let n = Value::Number(*x as u8 as f64);
                self.loose_eq(host, &n, o)?
            }
            (Value::Number(n), s @ Value::String(_)) | (s @ Value::String(_), Value::Number(n)) => {
                *n == s.primitive_number(self.version)
            }
            (o @ Value::Object(_), p) | (p, o @ Value::Object(_)) => {
                let ov = self.value_of(host, o)?;
                if ov.is_primitive() { self.loose_eq(host, &ov, p)? } else { false }
            }
            _ => false,
        })
    }

    fn same_clip(&self, host: &dyn Avm1Host, a: ObjRef, b: ObjRef) -> bool {
        match (&self.heap.get(a).kind, &self.heap.get(b).kind) {
            (Kind::Clip(x), Kind::Clip(y)) => x == y && host.alive(*x),
            _ => false,
        }
    }

    /// Less2: true, false or undefined (NaN).
    pub fn less(&mut self, host: &mut dyn Avm1Host, a: &Value, b: &Value) -> Res<Value> {
        let pa = self.value_of(host, a)?;
        if matches!(&pa, Value::Object(o) if !matches!(self.heap.get(*o).kind, Kind::Clip(_))) {
            return Ok(Value::Bool(false));
        }
        let pb = self.value_of(host, b)?;
        if matches!(&pb, Value::Object(o) if !matches!(self.heap.get(*o).kind, Kind::Clip(_))) {
            return Ok(Value::Bool(false));
        }
        Ok(match (&pa, &pb) {
            (Value::String(x), Value::String(y)) => Value::Bool(x.encode_utf16().lt(y.encode_utf16())),
            _ => {
                let x = pa.primitive_number(self.version);
                let y = pb.primitive_number(self.version);
                match x.partial_cmp(&y) {
                    Some(o) => Value::Bool(o == std::cmp::Ordering::Less),
                    None => Value::Undefined,
                }
            }
        })
    }

    pub fn instance_of(&mut self, host: &mut dyn Avm1Host, v: &Value, class: &Value) -> Res<bool> {
        let (Value::Object(o), Value::Object(c)) = (v, class) else {
            return Ok(false);
        };
        let pa = self.names.prototype;
        let Value::Object(proto) = self.get(host, *c, pa)? else {
            return Ok(false);
        };
        let mut cur = self.heap.get(*o).proto;
        for _ in 0..256 {
            let Some(p) = cur else {
                break;
            };
            if p == proto {
                return Ok(true);
            }
            if self.heap.get(p).interfaces.contains(c) {
                return Ok(true);
            }
            cur = self.heap.get(p).proto;
        }
        // Interfaces on the instance's own prototypes.
        if self.heap.get(*o).interfaces.contains(c) {
            return Ok(true);
        }
        Ok(false)
    }

    // ---- calls ----

    /// Calls `f` with `this`; non-functions give undefined.
    pub fn call(&mut self, host: &mut dyn Avm1Host, f: Value, this: Value, args: &[Value]) -> Res<Value> {
        self.call_depth(host, f, this, args, 0, None)
    }

    pub(crate) fn call_depth(
        &mut self,
        host: &mut dyn Avm1Host,
        f: Value,
        this: Value,
        args: &[Value],
        depth: u8,
        construct: Option<ObjRef>,
    ) -> Res<Value> {
        let Value::Object(fo) = f else {
            return Ok(Value::Undefined);
        };
        let func = match &self.heap.get(fo).kind {
            Kind::Function(func) => func.clone(),
            Kind::Super { this: sthis, proto } => {
                // `super(...)`: the prototype's constructor on this.
                let sthis = sthis.clone();
                let Some(p) = *proto else {
                    return Ok(Value::Undefined);
                };
                let ca = self.names.constructor_;
                let c = match self.get_own_raw(p, ca) {
                    Some(c) => c,
                    None => {
                        let cn = self.names.constructor;
                        self.get(host, p, cn)?
                    }
                };
                return self.call_depth(host, c, sthis, args, depth.saturating_add(1), None);
            }
            _ => return Ok(Value::Undefined),
        };
        match func {
            Func::Native { call, construct: ctor } => {
                if self.reentry >= crate::MAX_REENTRY {
                    return Err(Avm1Error::RecursionLimit);
                }
                self.reentry += 1;
                let r = match (construct, ctor) {
                    (Some(_), Some(c)) => c(self, host, this, args),
                    _ => call(self, host, this, args),
                };
                self.reentry -= 1;
                r
            }
            Func::Bound { target, this: bthis } => self.call_depth(host, Value::Object(target), bthis, args, depth, construct),
            Func::Script(sf) => {
                if self.reentry >= crate::MAX_REENTRY {
                    return Err(Avm1Error::RecursionLimit);
                }
                self.reentry += 1;
                let base = self.frames.len();
                let r = self
                    .push_call(host, &sf, fo, this, args, depth, crate::interp::RetMode::Rust, construct)
                    .and_then(|_| self.run(host, base));
                self.reentry -= 1;
                let r = r.map(|_| std::mem::take(&mut self.ret));
                if r.is_err() {
                    self.unwind_to(base);
                }
                r
            }
        }
    }

    /// Calls `obj.name(args)`.
    pub fn call_method(&mut self, host: &mut dyn Avm1Host, obj: &Value, name: &str, args: &[Value]) -> Res<Value> {
        let a = self.atoms.intern(name);
        let f = self.get_member(host, obj, a)?;
        self.call(host, f, obj.clone(), args)
    }

    /// `new ctor(args)`.
    pub fn construct(&mut self, host: &mut dyn Avm1Host, ctor: &Value, args: &[Value]) -> Res<Value> {
        let Value::Object(c) = ctor else {
            return Ok(Value::Undefined);
        };
        let c = *c;
        if !self.heap.get(c).is_function() {
            return Ok(Value::Undefined);
        }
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
        let r = self.call_depth(host, ctor.clone(), Value::Object(this), args, 0, Some(this))?;
        // Native constructors may hand back their own object.
        if let Func::Native { construct: Some(_), .. } = match &self.heap.get(c).kind {
            Kind::Function(f) => f,
            _ => unreachable!(),
        } {
            if let Value::Object(_) = r {
                return Ok(r);
            }
        }
        if let Kind::Function(Func::Native { construct: None, .. }) = &self.heap.get(c).kind {
            if let Value::Object(o) = r {
                if o != this {
                    return Ok(r);
                }
            }
        }
        Ok(Value::Object(this))
    }

    /// Throws `v` as a script exception.
    pub fn throw<T>(&self, v: Value) -> Res<T> {
        Err(Avm1Error::Thrown(v))
    }

    /// The array elements of an Array object (or None).
    pub fn array_items(&self, v: &Value) -> Option<Vec<Value>> {
        match v {
            Value::Object(o) => match &self.heap.get(*o).kind {
                Kind::Array(a) => Some(a.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn native(&self, v: &Value) -> Option<&Native> {
        match v {
            Value::Object(o) => match &self.heap.get(*o).kind {
                Kind::Native(n) => Some(n),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn native_mut(&mut self, v: &Value) -> Option<&mut Native> {
        match v {
            Value::Object(o) => match &mut self.heap.get_mut(*o).kind {
                Kind::Native(n) => Some(n),
                _ => None,
            },
            _ => None,
        }
    }
}

/// The root of the level holding `d`.
pub fn root_of(host: &dyn Avm1Host, d: DisplayId) -> DisplayId {
    let mut cur = d;
    for _ in 0..1024 {
        match host.parent(cur) {
            Some(p) => cur = p,
            None => break,
        }
    }
    cur
}

//! AMF0 and AMF3 (ByteArray.writeObject, SharedObject).

use flint_heap::ObjRef;

use crate::builtins::{array, date, json, object, xml};
use crate::bytes::ByteArray;
use crate::object::{Key, NativeData, Ty};
use crate::strs::AvmStr;
use crate::value::{Value, to_i32};
use crate::{ClassId, Cx, Res};

pub fn encode(cx: &mut Cx, v: &Value, amf3: bool) -> Res<Vec<u8>> {
    let mut w = Writer::default();
    w.value(cx, v, amf3)?;
    Ok(w.out)
}

#[derive(Default)]
pub struct Writer {
    pub out: Vec<u8>,
    objects0: Vec<ObjRef>,
    objects: Vec<ObjRef>,
    strings: Vec<AvmStr>,
    traits: Vec<(String, Vec<AvmStr>, bool)>,
    depth: u32,
}

/// The name a class was registered under.
fn alias(cx: &Cx, c: ClassId) -> Option<AvmStr> {
    cx.avm.aliases.iter().find(|a| a.1 == c).map(|a| a.0.clone())
}

/// A class's members AMF writes: public variables and read-write accessors.
fn sealed(cx: &Cx, v: &Value) -> Vec<AvmStr> {
    json::public_props(cx, v)
        .into_iter()
        .filter(|n| {
            let d = cx.avm.class(cx.avm.class_of(v));
            let a = d.props.iter().find(|p| cx.avm.names.str(*p.0) == n);
            !matches!(
                a.and_then(|a| a.1.find(&[crate::names::PUBLIC])),
                Some(crate::object::Prop::Accessor { set: None, .. })
            )
        })
        .collect()
}

impl Writer {
    pub fn value(&mut self, cx: &mut Cx, v: &Value, amf3: bool) -> Res<()> {
        if self.depth > 200 {
            self.out.push(if amf3 { 1 } else { 5 });
            return Ok(());
        }
        self.depth += 1;
        let r = if amf3 { self.value3(cx, v) } else { self.value0(cx, v) };
        self.depth -= 1;
        r
    }

    fn utf(&mut self, s: &str) {
        let b = &s.as_bytes()[..s.len().min(65535)];
        self.out.extend((b.len() as u16).to_be_bytes());
        self.out.extend(b);
    }

    fn value0(&mut self, cx: &mut Cx, v: &Value) -> Res<()> {
        let o = match v {
            Value::Undefined => {
                self.out.push(6);
                return Ok(());
            }
            Value::Null => {
                self.out.push(5);
                return Ok(());
            }
            Value::Bool(b) => {
                self.out.extend([1, *b as u8]);
                return Ok(());
            }
            Value::Str(s) => {
                let s = s.to_utf8();
                if s.len() > 65535 {
                    self.out.push(0xC);
                    self.out.extend((s.len() as u32).to_be_bytes());
                    self.out.extend(s.as_bytes());
                } else {
                    self.out.push(2);
                    self.utf(&s);
                }
                return Ok(());
            }
            Value::Obj(o) => *o,
            v => {
                self.out.push(0);
                self.out.extend(v.prim_number().to_be_bytes());
                return Ok(());
            }
        };
        if let Some(i) = self.objects0.iter().position(|x| *x == o) {
            self.out.push(7);
            self.out.extend((i as u16).to_be_bytes());
            return Ok(());
        }
        self.objects0.push(o);
        match &cx.avm.heap.get(o).native {
            NativeData::Func(_) | NativeData::Class(_) => self.out.push(6),
            NativeData::Date(t) => {
                self.out.push(0xB);
                self.out.extend(t.to_be_bytes());
                self.out.extend([0, 0]);
            }
            NativeData::Array(a) => {
                let a = a.clone();
                let extra = object::keys(cx, o);
                self.out.push(8);
                self.out.extend((a.len() as u32).to_be_bytes());
                for (i, x) in a.iter().enumerate() {
                    self.utf(&i.to_string());
                    self.value0(cx, x)?;
                }
                for (n, x) in extra {
                    self.utf(&n.to_utf8());
                    self.value0(cx, &x)?;
                }
                self.out.extend([0, 0, 9]);
            }
            NativeData::Xml(_) | NativeData::XmlList(_) => {
                let s = xml::to_xml_string(cx, v);
                self.out.push(0xF);
                self.out.extend((s.len() as u32).to_be_bytes());
                self.out.extend(s.as_bytes());
            }
            NativeData::Bytes(_) | NativeData::VecInt(_) | NativeData::VecUint(_) | NativeData::VecNumber(_)
            | NativeData::VecObj(_) | NativeData::Dict => {
                self.out.push(0x11);
                self.value3(cx, v)?;
            }
            _ => {
                let c = cx.avm.heap.get(o).class;
                match alias(cx, c) {
                    Some(a) => {
                        self.out.push(0x10);
                        self.utf(&a.to_utf8());
                    }
                    None => self.out.push(3),
                }
                for n in sealed(cx, v) {
                    let x = cx.get_public(v, &n.to_utf8())?;
                    self.utf(&n.to_utf8());
                    self.value0(cx, &x)?;
                }
                for (n, x) in object::keys(cx, o) {
                    if cx.is_callable(&x) {
                        continue;
                    }
                    self.utf(&n.to_utf8());
                    self.value0(cx, &x)?;
                }
                self.out.extend([0, 0, 9]);
            }
        }
        Ok(())
    }

    fn u29(&mut self, n: u32) {
        let n = n & 0x1FFF_FFFF;
        if n < 0x80 {
            self.out.push(n as u8);
        } else if n < 0x4000 {
            self.out.extend([(n >> 7) as u8 | 0x80, n as u8 & 0x7F]);
        } else if n < 0x20_0000 {
            self.out.extend([(n >> 14) as u8 | 0x80, (n >> 7) as u8 | 0x80, n as u8 & 0x7F]);
        } else {
            self.out.extend([(n >> 22) as u8 | 0x80, (n >> 15) as u8 | 0x80, (n >> 8) as u8 | 0x80, n as u8]);
        }
    }

    /// An AMF3 string without its marker.
    pub fn str3(&mut self, s: &AvmStr) {
        if s.is_empty() {
            self.out.push(1);
            return;
        }
        if let Some(i) = self.strings.iter().position(|x| x == s) {
            self.u29((i as u32) << 1);
            return;
        }
        self.strings.push(s.clone());
        let b = s.to_utf8();
        self.u29((b.len() as u32) << 1 | 1);
        self.out.extend(b.as_bytes());
    }

    fn value3(&mut self, cx: &mut Cx, v: &Value) -> Res<()> {
        let num = |w: &mut Writer, n: f64| {
            w.out.push(5);
            w.out.extend(n.to_be_bytes());
        };
        let o = match v {
            Value::Undefined => {
                self.out.push(0);
                return Ok(());
            }
            Value::Null => {
                self.out.push(1);
                return Ok(());
            }
            Value::Bool(b) => {
                self.out.push(2 + *b as u8);
                return Ok(());
            }
            Value::Str(s) => {
                self.out.push(6);
                self.str3(s);
                return Ok(());
            }
            Value::Number(n) => {
                let i = to_i32(*n);
                if i as f64 == *n && (-(1 << 28)..1 << 28).contains(&i) && !(i == 0 && n.is_sign_negative()) {
                    self.out.push(4);
                    self.u29(i as u32);
                } else {
                    num(self, *n);
                }
                return Ok(());
            }
            Value::Int(_) | Value::Uint(_) => {
                let n = v.prim_number();
                let i = to_i32(n);
                if i as f64 == n && (-(1 << 28)..1 << 28).contains(&i) {
                    self.out.push(4);
                    self.u29(i as u32);
                } else {
                    num(self, n);
                }
                return Ok(());
            }
            Value::Obj(o) => *o,
        };
        let marker = match &cx.avm.heap.get(o).native {
            NativeData::Func(_) | NativeData::Class(_) => {
                self.out.push(0);
                return Ok(());
            }
            NativeData::Date(_) => 8,
            NativeData::Array(_) => 9,
            NativeData::Xml(_) | NativeData::XmlList(_) => 0xB,
            NativeData::Bytes(_) => 0xC,
            NativeData::VecInt(_) => 0xD,
            NativeData::VecUint(_) => 0xE,
            NativeData::VecNumber(_) => 0xF,
            NativeData::VecObj(_) => 0x10,
            NativeData::Dict => 0x11,
            _ => 0xA,
        };
        self.out.push(marker);
        if let Some(i) = self.objects.iter().position(|x| *x == o) {
            self.u29((i as u32) << 1);
            return Ok(());
        }
        self.objects.push(o);
        match &cx.avm.heap.get(o).native {
            NativeData::Date(t) => {
                let t = *t;
                self.out.push(1);
                self.out.extend(t.to_be_bytes());
            }
            NativeData::Array(a) => {
                let a = a.clone();
                self.u29((a.len() as u32) << 1 | 1);
                for (n, x) in object::keys(cx, o) {
                    self.str3(&n);
                    self.value(cx, &x, true)?;
                }
                self.out.push(1);
                for x in &a {
                    self.value(cx, x, true)?;
                }
            }
            NativeData::Xml(_) | NativeData::XmlList(_) => {
                let s = xml::to_xml_string(cx, v);
                self.u29((s.len() as u32) << 1 | 1);
                self.out.extend(s.as_bytes());
            }
            NativeData::Bytes(b) => {
                let d = b.data.clone();
                self.u29((d.len() as u32) << 1 | 1);
                self.out.extend(d);
            }
            NativeData::VecInt(l) => {
                let (l, f) = (l.v.clone(), l.fixed);
                self.u29((l.len() as u32) << 1 | 1);
                self.out.push(f as u8);
                for x in l {
                    self.out.extend(x.to_be_bytes());
                }
            }
            NativeData::VecUint(l) => {
                let (l, f) = (l.v.clone(), l.fixed);
                self.u29((l.len() as u32) << 1 | 1);
                self.out.push(f as u8);
                for x in l {
                    self.out.extend(x.to_be_bytes());
                }
            }
            NativeData::VecNumber(l) => {
                let (l, f) = (l.v.clone(), l.fixed);
                self.u29((l.len() as u32) << 1 | 1);
                self.out.push(f as u8);
                for x in l {
                    self.out.extend(x.to_be_bytes());
                }
            }
            NativeData::VecObj(l) => {
                let (l, f, t) = (l.v.clone(), l.fixed, l.ty);
                self.u29((l.len() as u32) << 1 | 1);
                self.out.push(f as u8);
                let n = match t {
                    Ty::Class(c) => alias(cx, c).unwrap_or_else(|| "*".into()),
                    _ => "*".into(),
                };
                self.str3(&n);
                for x in &l {
                    self.value(cx, x, true)?;
                }
            }
            NativeData::Dict => {
                let l: Vec<(Value, Value)> = match cx.avm.heap.get(o).dynamic() {
                    Some(d) => d
                        .iter()
                        .map(|(k, ob, x)| (ob.map(Value::Obj).unwrap_or_else(|| cx.avm.key_value(k)), x.clone()))
                        .collect(),
                    None => Vec::new(),
                };
                self.u29((l.len() as u32) << 1 | 1);
                self.out.push(0);
                for (k, x) in l {
                    self.value(cx, &k, true)?;
                    self.value(cx, &x, true)?;
                }
            }
            _ => {
                let c = cx.avm.heap.get(o).class;
                let name = alias(cx, c).unwrap_or_else(|| "".into());
                let iface = cx.avm.native_class("IExternalizable");
                if !name.is_empty() && cx.avm.is_subclass(c, iface) {
                    self.out.push(7);
                    self.str3(&name);
                    let ba = crate::builtins::byte_array::make(cx, Vec::new());
                    cx.call_public(v, "writeExternal", &[ba.clone()])?;
                    if let Some(d) = ba.obj().and_then(|o| crate::builtins::byte_array::data_of(cx, o)) {
                        self.out.extend(d.clone());
                    }
                    return Ok(());
                }
                let s = sealed(cx, v);
                let dynamic = !cx.avm.class(c).sealed;
                let key = (name.to_string(), s.clone(), dynamic);
                match self.traits.iter().position(|t| *t == key) {
                    Some(i) => self.u29((i as u32) << 2 | 1),
                    None => {
                        self.traits.push(key);
                        self.u29((s.len() as u32) << 4 | (dynamic as u32) << 3 | 3);
                        self.str3(&name);
                        for n in &s {
                            self.str3(n);
                        }
                    }
                }
                for n in &s {
                    let x = cx.get_public(v, &n.to_utf8())?;
                    self.value(cx, &x, true)?;
                }
                if dynamic {
                    for (n, x) in object::keys(cx, o) {
                        if cx.is_callable(&x) {
                            continue;
                        }
                        self.str3(&n);
                        self.value(cx, &x, true)?;
                    }
                    self.out.push(1);
                }
            }
        }
        Ok(())
    }
}

pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
    objects0: Vec<Value>,
    objects: Vec<Value>,
    strings: Vec<AvmStr>,
    traits: Vec<(AvmStr, Vec<AvmStr>, bool, bool)>,
    depth: u32,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, pos: 0, objects0: Vec::new(), objects: Vec::new(), strings: Vec::new(), traits: Vec::new(), depth: 0 }
    }

    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let r = self.data.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(r)
    }
    pub fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }
    pub fn utf(&mut self) -> Option<AvmStr> {
        let n = self.u16()? as usize;
        Some(AvmStr::from_utf8_lenient(self.take(n)?))
    }

    /// A value; objects read are kept alive by `avm.roots` until the end.
    pub fn value(&mut self, cx: &mut Cx, amf3: bool) -> Option<Value> {
        if self.depth > 200 {
            return None;
        }
        self.depth += 1;
        let r = if amf3 { self.value3(cx) } else { self.value0(cx) };
        self.depth -= 1;
        r
    }

    fn props0(&mut self, cx: &mut Cx, v: &Value) -> Option<()> {
        loop {
            let n = self.utf()?;
            if n.is_empty() {
                if self.data.get(self.pos) == Some(&9) {
                    self.pos += 1;
                }
                return Some(());
            }
            let x = self.value(cx, false)?;
            put(cx, v, &n, x);
        }
    }

    fn value0(&mut self, cx: &mut Cx) -> Option<Value> {
        Some(match self.u8()? {
            0 => Value::Number(self.f64()?),
            1 => Value::Bool(self.u8()? != 0),
            2 => Value::Str(self.utf()?),
            3 => {
                let o = Value::Obj(cx.avm.new_object());
                self.objects0.push(o.clone());
                self.props0(cx, &o)?;
                o
            }
            5 => Value::Null,
            6 | 0xD => Value::Undefined,
            7 => {
                let i = self.u16()? as usize;
                self.objects0.get(i).cloned()?
            }
            8 => {
                self.u32()?;
                let o = cx.avm.new_array(Vec::new());
                self.objects0.push(o.clone());
                self.props0(cx, &o)?;
                o
            }
            0xA => {
                let n = self.u32()?;
                let o = cx.avm.new_array(Vec::new());
                self.objects0.push(o.clone());
                for _ in 0..n {
                    let x = self.value(cx, false)?;
                    if let Some(a) = o.obj().and_then(|o| array::arr_mut(cx, o)) {
                        a.push(x);
                    }
                }
                o
            }
            0xB => {
                let t = self.f64()?;
                self.u16()?;
                let c = cx.avm.known.date;
                let o = Value::Obj(cx.avm.alloc(c, NativeData::Date(t)));
                self.objects0.push(o.clone());
                o
            }
            0xC => {
                let n = self.u32()? as usize;
                Value::Str(AvmStr::from_utf8_lenient(self.take(n)?))
            }
            0xF => {
                let n = self.u32()? as usize;
                let s = AvmStr::from_utf8_lenient(self.take(n)?);
                cx.make("XML", &[Value::Str(s)]).ok()?
            }
            0x10 => {
                let n = self.utf()?;
                let o = typed(cx, &n);
                self.objects0.push(o.clone());
                self.props0(cx, &o)?;
                o
            }
            0x11 => self.value(cx, true)?,
            _ => return None,
        })
    }

    fn u29(&mut self) -> Option<u32> {
        let mut n = 0u32;
        for _ in 0..3 {
            let b = self.u8()?;
            n = n << 7 | (b & 0x7F) as u32;
            if b & 0x80 == 0 {
                return Some(n);
            }
        }
        Some(n << 8 | self.u8()? as u32)
    }

    pub fn str3(&mut self) -> Option<AvmStr> {
        let n = self.u29()?;
        if n & 1 == 0 {
            return self.strings.get(n as usize >> 1).cloned();
        }
        let s = AvmStr::from_utf8_lenient(self.take(n as usize >> 1)?);
        if !s.is_empty() {
            self.strings.push(s.clone());
        }
        Some(s)
    }

    fn value3(&mut self, cx: &mut Cx) -> Option<Value> {
        let m = self.u8()?;
        match m {
            0 => return Some(Value::Undefined),
            1 => return Some(Value::Null),
            2 | 3 => return Some(Value::Bool(m == 3)),
            4 => return Some(Value::Int((self.u29()? as i32) << 3 >> 3)),
            5 => return Some(Value::Number(self.f64()?)),
            6 => return Some(Value::Str(self.str3()?)),
            _ => {}
        }
        let h = self.u29()?;
        if h & 1 == 0 {
            return self.objects.get(h as usize >> 1).cloned();
        }
        let n = h as usize >> 1;
        let slot = self.objects.len();
        self.objects.push(Value::Null);
        Some(match m {
            8 => {
                let t = self.f64()?;
                let c = cx.avm.known.date;
                let o = Value::Obj(cx.avm.alloc(c, NativeData::Date(t)));
                self.objects[slot] = o.clone();
                o
            }
            7 | 0xB => {
                let s = AvmStr::from_utf8_lenient(self.take(n)?);
                let o = cx.make("XML", &[Value::Str(s)]).ok()?;
                self.objects[slot] = o.clone();
                o
            }
            9 => {
                let o = cx.avm.new_array(Vec::new());
                self.objects[slot] = o.clone();
                loop {
                    let k = self.str3()?;
                    if k.is_empty() {
                        break;
                    }
                    let x = self.value(cx, true)?;
                    put(cx, &o, &k, x);
                }
                for _ in 0..n {
                    let x = self.value(cx, true)?;
                    if let Some(a) = o.obj().and_then(|o| array::arr_mut(cx, o)) {
                        a.push(x);
                    }
                }
                o
            }
            0xC => {
                let d = self.take(n)?.to_vec();
                let c = cx.avm.known.byte_array;
                let o = Value::Obj(cx.avm.alloc(c, NativeData::Bytes(Box::new(ByteArray { data: d, ..ByteArray::default() }))));
                self.objects[slot] = o.clone();
                o
            }
            0xD..=0x10 => {
                let fixed = self.u8()? != 0;
                let mut l = Vec::new();
                let mut t = Ty::Any;
                match m {
                    0xD => {
                        t = Ty::Int;
                        for _ in 0..n {
                            l.push(Value::Int(self.u32()? as i32));
                        }
                    }
                    0xE => {
                        t = Ty::Uint;
                        for _ in 0..n {
                            l.push(Value::Uint(self.u32()?));
                        }
                    }
                    0xF => {
                        t = Ty::Number;
                        for _ in 0..n {
                            l.push(Value::Number(self.f64()?));
                        }
                    }
                    _ => {
                        let name = self.str3()?;
                        if let Some(a) = cx.avm.aliases.iter().find(|a| a.0 == name) {
                            t = Ty::Class(a.1);
                        }
                        for _ in 0..n {
                            l.push(self.value(cx, true)?);
                        }
                    }
                }
                let o = cx.avm.new_vector(t, l);
                cx.set_public(&o, "fixed", Value::Bool(fixed)).ok()?;
                self.objects[slot] = o.clone();
                o
            }
            0x11 => {
                self.u8()?;
                let o = cx.make("Dictionary", &[]).ok()?;
                self.objects[slot] = o.clone();
                for _ in 0..n {
                    let k = self.value(cx, true)?;
                    let x = self.value(cx, true)?;
                    let key = cx.pkey(&o, &k).ok()?;
                    cx.set_pn(&o, &crate::props::Pn::public(key), x, false).ok()?;
                }
                o
            }
            0xA => {
                let t = if h & 2 == 0 {
                    self.traits.get(h as usize >> 2).cloned()?
                } else {
                    let (ext, dynamic, count) = (h & 4 != 0, h & 8 != 0, h >> 4);
                    let name = self.str3()?;
                    let mut l = Vec::new();
                    if !ext {
                        for _ in 0..count {
                            l.push(self.str3()?);
                        }
                    }
                    let t = (name, l, dynamic, ext);
                    self.traits.push(t.clone());
                    t
                };
                let o = typed(cx, &t.0);
                self.objects[slot] = o.clone();
                if t.3 {
                    // The object reads the rest itself.
                    let ba = crate::builtins::byte_array::make(cx, self.data[self.pos..].to_vec());
                    cx.call_public(&o, "readExternal", &[ba.clone()]).ok()?;
                    self.pos += crate::builtins::byte_array::ba(cx, &ba).ok()?.pos;
                    return Some(o);
                }
                for k in &t.1 {
                    let x = self.value(cx, true)?;
                    put(cx, &o, k, x);
                }
                if t.2 {
                    loop {
                        let k = self.str3()?;
                        if k.is_empty() {
                            break;
                        }
                        let x = self.value(cx, true)?;
                        put(cx, &o, &k, x);
                    }
                }
                o
            }
            _ => return None,
        })
    }
}

/// An object of the class registered under an alias, or a plain one.
fn typed(cx: &mut Cx, name: &AvmStr) -> Value {
    let c = cx.avm.aliases.iter().find(|a| a.0 == *name).map(|a| a.1);
    if let Some(c) = c {
        if let Ok(v) = cx.construct_class(c, &[]) {
            return v;
        }
    }
    Value::Obj(cx.avm.new_object())
}

/// Sets a member while reading; what does not fit is dropped.
fn put(cx: &mut Cx, o: &Value, k: &AvmStr, v: Value) {
    let Ok(key) = cx.pkey(o, &Value::Str(k.clone())) else {
        return;
    };
    let plain = match o {
        Value::Obj(r) => cx.avm.heap.get(*r).class == cx.avm.known.object,
        _ => false,
    };
    if let (true, Value::Obj(r)) = (plain, o) {
        let key: Key = cx.key_of(key);
        cx.avm.heap.get_mut(*r).dynamic_mut().set(key, v);
        return;
    }
    let _ = cx.set_pn(o, &crate::props::Pn::public(key), v, false);
}

#[allow(unused)]
fn unused(cx: &Cx, v: &Value) -> f64 {
    date::time(cx, v)
}

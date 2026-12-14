//! Object, Class, Function and the global functions.

use std::rc::Rc;

use crate::natives::{NativeFn, Pack};
use crate::object::{Func, Key, KeyKind, NativeData};
use crate::props::Pn;
use crate::strs::AvmStr;
use crate::value::{Value, parse_float, parse_int};
use crate::{Avm2, Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class Object dynamic
class Class dynamic
 g prototype:Object length:int
class Function dynamic
 g length:int
 m call:* apply:*
class Boolean final
 m toString:String valueOf:Boolean
fn trace:void isNaN:Boolean isFinite:Boolean parseInt:Number parseFloat:Number
fn escape:String unescape:String encodeURI:String encodeURIComponent:String decodeURI:String decodeURIComponent:String
fn isXMLName:Boolean
",
    fns: &[
        ("Object()", object_call),
        ("Object!", object_call),
        ("Class.prototype", class_prototype),
        ("Class.length", |_, _, _| Ok(Value::Int(1))),
        ("Function.length", function_length),
        ("Function.call", function_call),
        ("Function.apply", function_apply),
        ("Function!", function_new),
        ("Boolean()", boolean),
        ("Boolean!", boolean),
        ("Boolean.toString", to_string_prim),
        ("Boolean.valueOf", value_of),
        ("trace", trace),
        ("isNaN", is_nan),
        ("isFinite", is_finite),
        ("parseInt", parse_int_fn),
        ("parseFloat", parse_float_fn),
        ("escape", escape),
        ("unescape", unescape),
        ("encodeURI", encode_uri),
        ("encodeURIComponent", encode_uri_component),
        ("decodeURI", decode_uri),
        ("decodeURIComponent", decode_uri_component),
        ("isXMLName", is_xml_name),
    ],
    allocs: &[],
};

fn object_call(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(match a.first() {
        None | Some(Value::Null | Value::Undefined) => Value::Obj(cx.avm.new_object()),
        Some(v) => v.clone(),
    })
}

fn class_prototype(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    Ok(cx.avm.as_class(this).and_then(|c| cx.avm.class(c).prototype).into())
}

fn function_length(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let n = match crate::props::native(cx, this) {
        Some(NativeData::Func(f)) => match f.func {
            Func::Abc(m) => {
                let m = &cx.avm.methods[m.0 as usize];
                m.abc.file.methods[m.idx as usize].params.len()
            }
            Func::Native(_) => 0,
        },
        _ => 0,
    };
    Ok(Value::Int(n as i32))
}

fn function_call(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let t = a.first().cloned().unwrap_or(Value::Null);
    cx.call_value(this, &t, a.get(1..).unwrap_or(&[]))
}

fn function_apply(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let t = a.first().cloned().unwrap_or(Value::Null);
    let args = match a.get(1) {
        None | Some(Value::Null | Value::Undefined) => Vec::new(),
        Some(v) => match crate::props::native(cx, v) {
            Some(NativeData::Array(l)) => l.clone(),
            _ => return Err(cx.type_error(1116, "second argument to Function.prototype.apply must be an array.")),
        },
    };
    cx.call_value(this, &t, &args)
}

/// `new Function()`: an empty function.
fn function_new(cx: &mut Cx, _: &Value, _: &[Value]) -> Res<Value> {
    fn nothing(_: &mut Cx, _: &Value, _: &[Value]) -> Res<Value> {
        Ok(Value::Undefined)
    }
    let f: NativeFn = nothing;
    Ok(Value::Obj(cx.avm.new_function(Func::Native(f), Rc::default(), None, None, crate::names::Atom(0))))
}

fn boolean(_: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(Value::Bool(a.first().is_some_and(|v| v.truthy())))
}

pub fn to_string_prim(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    match this {
        Value::Obj(_) => object_to_string(cx, this, &[]),
        v => Ok(Value::Str(cx.to_str(v)?)),
    }
}

pub fn value_of(_: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    Ok(this.clone())
}

// Object.prototype

pub fn object_to_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let c = cx.avm.class_of(this);
    let d = cx.avm.class(c);
    let n = cx.avm.names.str(d.name.name).to_string();
    Ok(match crate::props::native(cx, this) {
        Some(NativeData::Class(_)) => format!("[class {n}]").into(),
        Some(NativeData::Func(_)) => "function Function() {}".into(),
        _ => format!("[object {n}]").into(),
    })
}

fn has_own_property(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let Some(k) = a.first() else {
        return Ok(Value::Bool(false));
    };
    let k = cx.pkey(this, k)?;
    // Any public trait counts, and (for a class's own code asking about
    // its internals) nothing else does.
    let r = cx.has_own(this, &Pn::public(k))?;
    if !r {
        // A prototype's native methods.
        if let (Value::Obj(o), crate::props::PKey::Atom(_)) = (this, k) {
            if matches!(cx.avm.heap.get(*o).native, NativeData::Proto(_)) {
                let v = cx.get_pn(this, &Pn::public(k))?;
                return Ok(Value::Bool(!matches!(v, Value::Undefined)));
            }
        }
    }
    Ok(Value::Bool(r))
}

fn property_is_enumerable(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let (Some(k), Value::Obj(o)) = (a.first(), this) else {
        return Ok(Value::Bool(false));
    };
    let pk = cx.pkey(this, k)?;
    if let (crate::props::PKey::Index(i), NativeData::Array(v)) = (pk, &cx.avm.heap.get(*o).native) {
        return Ok(Value::Bool((i as usize) < v.len()));
    }
    let k = cx.key_of(pk);
    let r = cx.avm.heap.get(*o).dynamic().is_some_and(|d| d.contains(k) && !d.is_hidden(k));
    Ok(Value::Bool(r))
}

fn set_property_is_enumerable(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    if let (Some(k), Value::Obj(o)) = (a.first(), this) {
        let k = cx.pkey(this, k)?;
        let k = cx.key_of(k);
        let on = cx.boolean(a, 1, true);
        cx.avm.heap.get_mut(*o).dynamic_mut().set_hidden(k, !on);
    }
    Ok(Value::Undefined)
}

fn is_prototype_of(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut p = a.first().and_then(|v| v.obj()).and_then(|o| cx.avm.heap.get(o).proto);
    while let Some(x) = p {
        if Some(x) == this.obj() {
            return Ok(Value::Bool(true));
        }
        p = cx.avm.heap.get(x).proto;
    }
    Ok(Value::Bool(false))
}

fn to_locale_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Str(cx.to_str(this)?))
}

/// Fills in Object.prototype.
pub fn prototype(avm: &mut Avm2) {
    let Some(p) = avm.class(avm.known.object).prototype else {
        return;
    };
    for (n, f) in [
        ("toString", object_to_string as NativeFn),
        ("valueOf", value_of),
        ("hasOwnProperty", has_own_property),
        ("propertyIsEnumerable", property_is_enumerable),
        ("setPropertyIsEnumerable", set_property_is_enumerable),
        ("isPrototypeOf", is_prototype_of),
        ("toLocaleString", to_locale_string),
    ] {
        let a = avm.names.atom(n);
        let f = avm.new_function(Func::Native(f), Rc::default(), None, None, a);
        avm.heap.get_mut(p).dynamic_mut().insert(Key::atom(a), Value::Obj(f), None, true);
    }
    for c in ["Function"] {
        let c = avm.native_class(c);
        avm.classes[c.0 as usize].sealed = false;
    }
}

// Global functions

fn trace(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let mut s = String::new();
    for (i, v) in a.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&cx.to_str(v)?.to_utf8());
    }
    cx.host.trace(&s);
    Ok(Value::Undefined)
}

fn is_nan(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(Value::Bool(cx.num(a, 0, f64::NAN)?.is_nan()))
}

fn is_finite(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(Value::Bool(cx.num(a, 0, f64::NAN)?.is_finite()))
}

fn parse_int_fn(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "NaN")?;
    let r = cx.int(a, 1, 0)?;
    Ok(Value::Number(parse_int(&s, r)))
}

fn parse_float_fn(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "NaN")?;
    Ok(Value::Number(parse_float(&s)))
}

fn escape(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "undefined")?;
    let mut out = String::new();
    for c in s.iter() {
        match char::from_u32(c as u32) {
            Some(ch) if ch.is_ascii_alphanumeric() || "@*_+-./".contains(ch) => out.push(ch),
            _ if c < 256 => out.push_str(&format!("%{c:02X}")),
            _ => out.push_str(&format!("%u{c:04X}")),
        }
    }
    Ok(out.into())
}

pub fn unescape_units(s: &AvmStr) -> AvmStr {
    let u = s.to_units();
    let hex = |b: &[u16]| -> Option<u16> {
        let mut v = 0u16;
        for c in b {
            v = v << 4 | char::from_u32(*c as u32)?.to_digit(16)? as u16;
        }
        Some(v)
    };
    let mut out = Vec::with_capacity(u.len());
    let mut i = 0;
    while i < u.len() {
        if u[i] == b'%' as u16 {
            if u.get(i + 1) == Some(&(b'u' as u16)) && i + 6 <= u.len() {
                if let Some(v) = hex(&u[i + 2..i + 6]) {
                    out.push(v);
                    i += 6;
                    continue;
                }
            } else if i + 3 <= u.len() {
                if let Some(v) = hex(&u[i + 1..i + 3]) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(u[i]);
        i += 1;
    }
    AvmStr::from_units(out)
}

fn unescape(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "undefined")?;
    Ok(Value::Str(unescape_units(&s)))
}

pub fn uri_encode(s: &str, keep: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || (b < 128 && keep.contains(c)) {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn encode_uri(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "undefined")?;
    Ok(uri_encode(&s.to_utf8(), "-_.!~*'();/?:@&=+$,#").into())
}

fn encode_uri_component(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "undefined")?;
    Ok(uri_encode(&s.to_utf8(), "-_.!~*'()").into())
}

/// Percent decoding; `keep` lists characters left escaped.
pub fn uri_decode(s: &str, keep: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let v = std::str::from_utf8(b.get(i + 1..i + 3)?).ok().and_then(|h| u8::from_str_radix(h, 16).ok())?;
            if v < 128 && keep.contains(v as char) {
                out.extend_from_slice(&b[i..i + 3]);
            } else {
                out.push(v);
            }
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

fn decode(cx: &mut Cx, a: &[Value], keep: &str, name: &str) -> Res<Value> {
    let s = cx.string(a, 0, "undefined")?;
    match uri_decode(&s.to_utf8(), keep) {
        Some(b) => Ok(Value::Str(AvmStr::from_utf8_lenient(&b))),
        None => Err(cx.error("URIError", 1052, &format!("Invalid URI passed to {name} function."))),
    }
}

fn decode_uri(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    decode(cx, a, ";/?:@&=+$,#", "decodeURI")
}

fn decode_uri_component(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    decode(cx, a, "", "decodeURIComponent")
}

fn is_xml_name(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "")?.to_string();
    let mut it = s.chars();
    let ok = it.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && it.all(|c| c.is_alphanumeric() || "_-.".contains(c));
    Ok(Value::Bool(ok))
}

/// Own dynamic property names, in order.
pub fn keys(cx: &Cx, o: flint_heap::ObjRef) -> Vec<(AvmStr, Value)> {
    let mut v = Vec::new();
    if let Some(d) = cx.avm.heap.get(o).dynamic() {
        for (k, ob, x) in d.iter() {
            if ob.is_none() {
                let n = match k.kind() {
                    KeyKind::Atom(a) => cx.avm.names.str(a).clone(),
                    KeyKind::Index(i) => AvmStr::from(i.to_string()),
                    KeyKind::Object => continue,
                };
                v.push((n, x.clone()));
            }
        }
    }
    v
}

//! String. Indices count UTF-16 units, as Flash's do.

use std::rc::Rc;

use crate::builtins::{arg, global};
use crate::object::Kind;
use crate::value::{AvmStr, Value};
use crate::{Avm1, Avm1Host, Res};

fn this_str(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value) -> Res<AvmStr> {
    if let Value::Object(o) = this {
        if let Kind::Boxed(Value::String(s)) = &avm.heap.get(*o).kind {
            return Ok(s.clone());
        }
    }
    avm.to_string(h, this)
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn from_units(u: &[u16]) -> Value {
    Value::String(Rc::from(String::from_utf16_lossy(u)))
}

fn call(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    Ok(Value::String(match args.first() {
        Some(v) => avm.to_string(h, v)?,
        None => Rc::from(""),
    }))
}

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = match args.first() {
        Some(v) => avm.to_string(h, v)?,
        None => Rc::from(""),
    };
    if let Value::Object(o) = this {
        avm.heap.get_mut(o).kind = Kind::Boxed(Value::String(s));
    }
    Ok(this)
}

fn to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::String(this_str(avm, h, &this)?))
}

fn char_at(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = units(&this_str(avm, h, &this)?);
    let i = avm.to_number(h, &arg(args, 0))?;
    if i < 0.0 || i.is_nan() && false || i >= s.len() as f64 {
        return Ok(Value::str(""));
    }
    let i = if i.is_nan() { 0 } else { i as usize };
    Ok(from_units(&s[i..i + 1]))
}

fn char_code_at(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = units(&this_str(avm, h, &this)?);
    let i = avm.to_number(h, &arg(args, 0))?;
    let i = if i.is_nan() { 0.0 } else { i.trunc() };
    if i < 0.0 || i >= s.len() as f64 {
        return Ok(Value::Number(f64::NAN));
    }
    Ok(Value::Number(s[i as usize] as f64))
}

fn concat(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let mut s = this_str(avm, h, &this)?.to_string();
    for a in args {
        s.push_str(&avm.to_string(h, a)?);
    }
    Ok(Value::from(s))
}

fn index_of(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = units(&this_str(avm, h, &this)?);
    let p = units(&avm.to_string(h, &arg(args, 0))?);
    let start = match args.get(1) {
        Some(v) if !matches!(v, Value::Undefined) => avm.to_i32(h, v)?.max(0) as usize,
        _ => 0,
    };
    if start > s.len() {
        return Ok(Value::Number(-1.0));
    }
    if p.is_empty() {
        return Ok(Value::Number(start as f64));
    }
    for i in start..s.len() {
        if s[i..].starts_with(&p) {
            return Ok(Value::Number(i as f64));
        }
    }
    Ok(Value::Number(-1.0))
}

fn last_index_of(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = units(&this_str(avm, h, &this)?);
    let p = units(&avm.to_string(h, &arg(args, 0))?);
    let start = match args.get(1) {
        Some(v) if !matches!(v, Value::Undefined) => {
            let n = avm.to_i32(h, v)?;
            if n < 0 {
                return Ok(Value::Number(-1.0));
            }
            n as usize
        }
        _ => s.len(),
    };
    if p.len() > s.len() {
        return Ok(Value::Number(-1.0));
    }
    let mut i = start.min(s.len() - p.len());
    loop {
        if s[i..].starts_with(&p) {
            return Ok(Value::Number(i as f64));
        }
        if i == 0 {
            break;
        }
        i -= 1;
    }
    Ok(Value::Number(-1.0))
}

fn idx(avm: &mut Avm1, h: &mut dyn Avm1Host, v: Option<&Value>, len: usize, default: usize, negative_from_end: bool) -> Res<usize> {
    match v {
        None | Some(Value::Undefined) => Ok(default),
        Some(v) => {
            let n = avm.to_number(h, v)?;
            let n = if n.is_nan() { 0.0 } else { n.trunc() };
            Ok(if n < 0.0 {
                if negative_from_end { (len as f64 + n).max(0.0) as usize } else { 0 }
            } else {
                (n as usize).min(len)
            })
        }
    }
}

fn slice(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = units(&this_str(avm, h, &this)?);
    let a = idx(avm, h, args.first(), s.len(), 0, true)?;
    let b = idx(avm, h, args.get(1), s.len(), s.len(), true)?;
    Ok(if a < b { from_units(&s[a..b]) } else { Value::str("") })
}

fn substring(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = units(&this_str(avm, h, &this)?);
    let a = idx(avm, h, args.first(), s.len(), 0, false)?;
    let b = idx(avm, h, args.get(1), s.len(), s.len(), false)?;
    let (a, b) = if a > b { (b, a) } else { (a, b) };
    Ok(from_units(&s[a..b]))
}

fn substr(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = units(&this_str(avm, h, &this)?);
    let a = idx(avm, h, args.first(), s.len(), 0, true)?;
    let n = match args.get(1) {
        None | Some(Value::Undefined) => s.len() - a,
        Some(v) => {
            let n = avm.to_number(h, v)?;
            if n.is_nan() || n <= 0.0 { 0 } else { (n as usize).min(s.len() - a) }
        }
    };
    Ok(from_units(&s[a..a + n]))
}

fn split(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let s = this_str(avm, h, &this)?;
    let limit = match args.get(1) {
        Some(v) if !matches!(v, Value::Undefined) => {
            let n = avm.to_number(h, v)?;
            if n < 0.0 || n.is_nan() { usize::MAX } else { n as usize }
        }
        _ => usize::MAX,
    };
    let parts: Vec<Value> = match args.first() {
        None | Some(Value::Undefined) => vec![Value::String(s.clone())],
        Some(d) => {
            let d = avm.to_string(h, d)?;
            if d.is_empty() {
                let u = units(&s);
                u.iter().map(|c| from_units(&[*c])).collect()
            } else {
                s.split(&*d).map(Value::from).collect()
            }
        }
    };
    let parts = parts.into_iter().take(limit).collect();
    Ok(Value::Object(avm.new_array(parts)))
}

fn to_lower(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::from(this_str(avm, h, &this)?.to_lowercase()))
}

fn to_upper(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::from(this_str(avm, h, &this)?.to_uppercase()))
}

fn from_char_code(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let mut u = Vec::with_capacity(args.len());
    for a in args {
        let c = avm.to_i32(h, a)? as u16;
        if c == 0 {
            break;
        }
        u.push(c);
    }
    Ok(from_units(&u))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.string;
    let ctor = avm.new_class(call, Some(construct), p);
    for (n, f) in [
        ("toString", to_string as crate::NativeFn),
        ("valueOf", to_string),
        ("charAt", char_at),
        ("charCodeAt", char_code_at),
        ("concat", concat),
        ("indexOf", index_of),
        ("lastIndexOf", last_index_of),
        ("slice", slice),
        ("substring", substring),
        ("substr", substr),
        ("split", split),
        ("toLowerCase", to_lower),
        ("toUpperCase", to_upper),
    ] {
        avm.define_fn(p, n, f);
    }
    avm.define_fn(ctor, "fromCharCode", from_char_code);
    global(avm, "String", Value::Object(ctor));
}

//! String.

use crate::builtins::object::value_of;
use crate::builtins::regexp;
use crate::natives::Pack;
use crate::object::NativeData;
use crate::strs::AvmStr;
use crate::value::Value;
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class String final
 g length:int
 m toString:String valueOf:String charAt:String charCodeAt:Number concat:String indexOf:int lastIndexOf:int
 m localeCompare:int match:* replace:String search:int slice:String split:Array substr:String substring:String
 m toLowerCase:String toUpperCase:String toLocaleLowerCase:String toLocaleUpperCase:String
 sm fromCharCode:String
",
    fns: &[
        ("String()", call),
        ("String!", construct),
        ("String.length", length),
        ("String.toString", value_of),
        ("String.valueOf", value_of),
        ("String.charAt", char_at),
        ("String.charCodeAt", char_code_at),
        ("String.concat", concat),
        ("String.indexOf", index_of),
        ("String.lastIndexOf", last_index_of),
        ("String.localeCompare", locale_compare),
        ("String.match", regexp::string_match),
        ("String.replace", regexp::string_replace),
        ("String.search", regexp::string_search),
        ("String.slice", slice),
        ("String.split", split),
        ("String.substr", substr),
        ("String.substring", substring),
        ("String.toLowerCase", lower),
        ("String.toUpperCase", upper),
        ("String.toLocaleLowerCase", lower),
        ("String.toLocaleUpperCase", upper),
        ("String.fromCharCode", from_char_code),
    ],
    allocs: &[],
};

fn call(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(Value::Str(cx.string(a, 0, "")?))
}

fn construct(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(Value::Str(cx.string(a, 0, "")?))
}

/// The receiver as a string (methods can be borrowed).
pub fn this(cx: &mut Cx, v: &Value) -> Res<AvmStr> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        v => cx.to_str(v),
    }
}

fn length(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Int(this(cx, t)?.len() as i32))
}

fn char_at(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let i = cx.num(a, 0, 0.0)?;
    let i = if i.is_nan() { 0.0 } else { i.trunc() };
    if i < 0.0 || i >= s.len() as f64 {
        return Ok("".into());
    }
    let i = i as usize;
    Ok(Value::Str(s.slice(i, i + 1)))
}

fn char_code_at(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let i = cx.num(a, 0, 0.0)?;
    let i = if i.is_nan() { 0.0 } else { i.trunc() };
    if i < 0.0 {
        return Ok(Value::Number(f64::NAN));
    }
    Ok(s.at(i as usize).map(|c| Value::Int(c as i32)).unwrap_or(Value::Number(f64::NAN)))
}

fn concat(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let mut s = this(cx, t)?;
    for v in a {
        s = s.concat(&cx.to_str(v)?);
    }
    Ok(Value::Str(s))
}

fn index_of(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let p = cx.string(a, 0, "undefined")?;
    let from = cx.num(a, 1, 0.0)?;
    let from = if from.is_nan() { 0.0 } else { from.clamp(0.0, s.len() as f64) };
    Ok(Value::Int(s.find(&p, from as usize).map_or(-1, |i| i as i32)))
}

fn last_index_of(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let p = cx.string(a, 0, "undefined")?;
    let from = cx.num(a, 1, f64::INFINITY)?;
    if from < 0.0 {
        return Ok(Value::Int(-1));
    }
    let from = if from.is_nan() { s.len() as f64 } else { from.min(s.len() as f64) };
    Ok(Value::Int(s.rfind(&p, from as usize).map_or(-1, |i| i as i32)))
}

fn locale_compare(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let o = cx.string(a, 0, "undefined")?;
    Ok(Value::Int(match s.cmp_units(&o) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }))
}

/// A position that counts from the end when negative.
fn index(n: f64, len: usize) -> usize {
    if n.is_nan() {
        return 0;
    }
    if n < 0.0 { (len as f64 + n.ceil()).max(0.0) as usize } else { n.min(len as f64) as usize }
}

fn slice(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let b = index(cx.num(a, 0, 0.0)?, s.len());
    let e = index(cx.num(a, 1, 2147483647.0)?, s.len());
    Ok(Value::Str(s.slice(b, e)))
}

fn substr(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let b = index(cx.num(a, 0, 0.0)?, s.len());
    let n = cx.num(a, 1, 2147483647.0)?;
    let n = if n.is_nan() { 0.0 } else { n };
    if n < 0.0 {
        // Counts back from the end, as Flash's does.
        let e = (s.len() as f64 + n).max(0.0) as usize;
        return Ok(Value::Str(s.slice(b, e)));
    }
    let e = (b as f64 + n).min(s.len() as f64) as usize;
    Ok(Value::Str(s.slice(b, e)))
}

fn substring(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let f = |n: f64| if n.is_nan() { 0 } else { n.clamp(0.0, s.len() as f64) as usize };
    let b = f(cx.num(a, 0, 0.0)?);
    let e = f(cx.num(a, 1, 2147483647.0)?);
    Ok(Value::Str(s.slice(b.min(e), b.max(e))))
}

fn split(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this(cx, t)?;
    let limit = match a.get(1) {
        None | Some(Value::Undefined) => u32::MAX,
        Some(_) => cx.uint(a, 1, u32::MAX)?,
    } as usize;
    if let Some(NativeData::RegExp(_)) = a.first().and_then(|v| crate::props::native(cx, v)) {
        return regexp::split(cx, &s, &a[0], limit);
    }
    if matches!(a.first(), None | Some(Value::Undefined)) {
        return Ok(cx.avm.new_array(vec![Value::Str(s)]));
    }
    let d = cx.string(a, 0, "")?;
    let mut v = Vec::new();
    if d.is_empty() {
        for i in 0..s.len().min(limit) {
            v.push(Value::Str(s.slice(i, i + 1)));
        }
    } else {
        let mut from = 0;
        while v.len() < limit {
            match s.find(&d, from) {
                Some(i) => {
                    v.push(Value::Str(s.slice(from, i)));
                    from = i + d.len();
                }
                None => {
                    v.push(Value::Str(s.slice(from, s.len())));
                    break;
                }
            }
        }
    }
    Ok(cx.avm.new_array(v))
}

fn lower(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Str(this(cx, t)?.to_lower()))
}

fn upper(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Str(this(cx, t)?.to_upper()))
}

fn from_char_code(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let mut v = Vec::with_capacity(a.len());
    for x in a {
        v.push(cx.to_int(x)? as u16);
    }
    Ok(Value::Str(AvmStr::from_units(v)))
}

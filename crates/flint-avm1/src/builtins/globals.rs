//! Global functions: escape, unescape, parseInt, parseFloat, isNaN,
//! isFinite, getVersion, updateAfterEvent, NaN, Infinity.

use crate::builtins::{arg, global};
use crate::value::{Value, escape, parse_float_impl, parse_int, unescape};
use crate::{Avm1, Avm1Host, Res};

fn g_escape(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let s = avm.to_string(h, &arg(args, 0))?;
    Ok(Value::from(escape(&s)))
}

fn g_unescape(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let s = avm.to_string(h, &arg(args, 0))?;
    Ok(Value::from(unescape(&s)))
}

fn g_parse_int(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let s = avm.to_string(h, &arg(args, 0))?;
    let radix = match args.get(1) {
        Some(v) if !v.is_nullish() => Some(avm.to_i32(h, v)?),
        _ => None,
    };
    Ok(Value::Number(parse_int(&s, radix)))
}

fn g_parse_float(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let s = avm.to_string(h, &arg(args, 0))?;
    Ok(Value::Number(parse_float_impl(&s, false)))
}

fn g_is_nan(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let n = avm.to_number(h, &arg(args, 0))?;
    Ok(Value::Bool(n.is_nan()))
}

fn g_is_finite(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let n = avm.to_number(h, &arg(args, 0))?;
    Ok(Value::Bool(n.is_finite()))
}

pub fn version_string() -> &'static str {
    "WIN 32,0,0,0"
}

fn get_version(_: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::str(version_string()))
}

pub fn init(avm: &mut Avm1) {
    for (n, f) in [
        ("escape", g_escape as crate::NativeFn),
        ("unescape", g_unescape),
        ("parseInt", g_parse_int),
        ("parseFloat", g_parse_float),
        ("isNaN", g_is_nan),
        ("isFinite", g_is_finite),
        ("getVersion", get_version),
        ("updateAfterEvent", crate::builtins::undef),
    ] {
        let fo = avm.new_native(f);
        global(avm, n, Value::Object(fo));
    }
    global(avm, "NaN", Value::Number(f64::NAN));
    global(avm, "Infinity", Value::Number(f64::INFINITY));
}

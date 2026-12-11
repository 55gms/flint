//! Number.

use crate::builtins::{arg, global};
use crate::object::{DONT_DELETE, DONT_ENUM, Kind, READ_ONLY};
use crate::value::{Value, f64_to_radix};
use crate::{Avm1, Avm1Host, Res};

fn prim(avm: &Avm1, this: &Value) -> Option<f64> {
    match this {
        Value::Number(n) => Some(*n),
        Value::Object(o) => match &avm.heap.get(*o).kind {
            Kind::Boxed(Value::Number(n)) => Some(*n),
            _ => None,
        },
        _ => None,
    }
}

fn call(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    Ok(Value::Number(match args.first() {
        Some(v) => avm.to_number(h, v)?,
        None => 0.0,
    }))
}

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let n = match args.first() {
        Some(v) => avm.to_number(h, v)?,
        None => 0.0,
    };
    if let Value::Object(o) = this {
        avm.heap.get_mut(o).kind = Kind::Boxed(Value::Number(n));
    }
    Ok(this)
}

fn to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(n) = prim(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let radix = match args.first() {
        Some(v) if !v.is_nullish() => avm.to_i32(h, v)?,
        _ => 10,
    };
    Ok(Value::from(f64_to_radix(n, radix.clamp(2, 36) as u32)))
}

fn value_of(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(prim(avm, &this).map(Value::Number).unwrap_or(Value::Undefined))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.number;
    let ctor = avm.new_class(call, Some(construct), p);
    avm.define_fn(p, "toString", to_string);
    avm.define_fn(p, "valueOf", value_of);
    let f = DONT_ENUM | DONT_DELETE | READ_ONLY;
    avm.define(ctor, "MAX_VALUE", Value::Number(f64::MAX), f);
    avm.define(ctor, "MIN_VALUE", Value::Number(5e-324), f);
    avm.define(ctor, "NaN", Value::Number(f64::NAN), f);
    avm.define(ctor, "NEGATIVE_INFINITY", Value::Number(f64::NEG_INFINITY), f);
    avm.define(ctor, "POSITIVE_INFINITY", Value::Number(f64::INFINITY), f);
    global(avm, "Number", Value::Object(ctor));
    let _ = arg;
}

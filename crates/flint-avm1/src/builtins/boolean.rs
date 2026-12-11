//! Boolean.

use crate::builtins::{arg, global};
use crate::object::Kind;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn prim(avm: &Avm1, this: &Value) -> Option<bool> {
    match this {
        Value::Bool(b) => Some(*b),
        Value::Object(o) => match &avm.heap.get(*o).kind {
            Kind::Boxed(Value::Bool(b)) => Some(*b),
            _ => None,
        },
        _ => None,
    }
}

fn call(avm: &mut Avm1, _: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    Ok(Value::Bool(args.first().is_some_and(|v| v.as_bool(avm.version))))
}

fn construct(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let b = args.first().is_some_and(|v| v.as_bool(avm.version));
    if let Value::Object(o) = this {
        avm.heap.get_mut(o).kind = Kind::Boxed(Value::Bool(b));
    }
    Ok(this)
}

fn to_string(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(match prim(avm, &this) {
        Some(b) => Value::str(if b { "true" } else { "false" }),
        None => Value::Undefined,
    })
}

fn value_of(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(prim(avm, &this).map(Value::Bool).unwrap_or(Value::Undefined))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.boolean;
    let ctor = avm.new_class(call, Some(construct), p);
    avm.define_fn(p, "toString", to_string);
    avm.define_fn(p, "valueOf", value_of);
    global(avm, "Boolean", Value::Object(ctor));
    let _ = arg;
}

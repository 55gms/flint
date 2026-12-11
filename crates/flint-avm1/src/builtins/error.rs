//! Error.

use crate::builtins::{arg, global};
use crate::object::DONT_ENUM;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    if let (Value::Object(o), Some(m)) = (&this, args.first()) {
        if !matches!(m, Value::Undefined) {
            let m = m.clone();
            avm.set_str(h, *o, "message", m)?;
        }
    }
    Ok(this)
}

fn call(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let o = avm.alloc(Some(avm.protos.error), crate::Kind::Plain);
    construct(avm, h, Value::Object(o), args)
}

fn to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::str("Error"));
    };
    let m = avm.get_str(h, o, "message")?;
    Ok(Value::String(avm.to_string(h, &m)?))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.error;
    let ctor = avm.new_class(call, Some(construct), p);
    avm.define(p, "message", Value::str("Error"), DONT_ENUM);
    avm.define(p, "name", Value::str("Error"), DONT_ENUM);
    avm.define_fn(p, "toString", to_string);
    global(avm, "Error", Value::Object(ctor));
    let _ = arg;
}

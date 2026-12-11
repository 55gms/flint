//! Button: getDepth, enabled, useHandCursor.

use crate::builtins::{global, this_clip};
use crate::object::DONT_ENUM;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn get_depth(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    match this_clip(avm, h, &this) {
        Some(d) => Ok(Value::Number(h.depth(d) as f64)),
        None => Ok(Value::Undefined),
    }
}

fn ctor(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(this)
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.button;
    let c = avm.new_class(ctor, None, p);
    avm.define_fn(p, "getDepth", get_depth);
    avm.define(p, "enabled", Value::Bool(true), DONT_ENUM);
    avm.define(p, "useHandCursor", Value::Bool(true), DONT_ENUM);
    global(avm, "Button", Value::Object(c));
}

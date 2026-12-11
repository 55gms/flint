//! Mouse: show, hide, listeners.

use crate::builtins::global;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn show(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    h.set_mouse_visible(true);
    Ok(Value::Number(0.0))
}

fn hide(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    h.set_mouse_visible(false);
    Ok(Value::Number(1.0))
}

pub fn init(avm: &mut Avm1) {
    let m = avm.mouse;
    avm.define_fn(m, "show", show);
    avm.define_fn(m, "hide", hide);
    global(avm, "Mouse", Value::Object(m));
}

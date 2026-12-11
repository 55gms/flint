//! TextField (filled in with text layout).

use crate::builtins::global;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn ctor(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(this)
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.textfield;
    let c = avm.new_class(ctor, None, p);
    global(avm, "TextField", Value::Object(c));
}

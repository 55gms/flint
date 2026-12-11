//! Selection: focus and the text selection.

use crate::builtins::{arg, global};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn get_focus(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(match h.focus() {
        Some(d) if h.alive(d) => Value::from(h.path(d)),
        _ => Value::Null,
    })
    .map(|v| {
        let _ = avm;
        v
    })
}

fn set_focus(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let t = match args.first() {
        None | Some(Value::Null) | Some(Value::Undefined) => None,
        Some(v) => avm.target_value(h, v)?,
    };
    Ok(Value::Bool(h.set_focus(t)))
}

fn begin(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(h.selection().0 as f64))
}

fn end(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(h.selection().1 as f64))
}

fn caret(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(h.selection().2 as f64))
}

fn set_selection(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let b = avm.to_i32(h, &arg(args, 0))?;
    let e = avm.to_i32(h, &arg(args, 1))?;
    h.set_selection(b, e);
    Ok(Value::Undefined)
}

pub fn init(avm: &mut Avm1) {
    let s = avm.selection;
    avm.define_fn(s, "getFocus", get_focus);
    avm.define_fn(s, "setFocus", set_focus);
    avm.define_fn(s, "getBeginIndex", begin);
    avm.define_fn(s, "getEndIndex", end);
    avm.define_fn(s, "getCaretIndex", caret);
    avm.define_fn(s, "setSelection", set_selection);
    global(avm, "Selection", Value::Object(s));
}

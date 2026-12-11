//! Key: isDown, getCode, getAscii, isToggled, key constants, listeners.

use crate::builtins::{arg, global};
use crate::object::{DONT_DELETE, DONT_ENUM, READ_ONLY};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn is_down(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let n = avm.to_number(h, &arg(args, 0))?;
    if !(0.0..256.0).contains(&n) {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Bool(h.key_down(n as u8)))
}

fn get_code(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(h.last_key().0 as f64))
}

fn get_ascii(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(h.last_key().1 as f64))
}

fn is_toggled(_: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Bool(false))
}

pub fn init(avm: &mut Avm1) {
    let k = avm.key;
    avm.define_fn(k, "isDown", is_down);
    avm.define_fn(k, "getCode", get_code);
    avm.define_fn(k, "getAscii", get_ascii);
    avm.define_fn(k, "isToggled", is_toggled);
    let fl = DONT_ENUM | DONT_DELETE | READ_ONLY;
    for (n, c) in [
        ("ALT", 18),
        ("BACKSPACE", 8),
        ("CAPSLOCK", 20),
        ("CONTROL", 17),
        ("DELETEKEY", 46),
        ("DOWN", 40),
        ("END", 35),
        ("ENTER", 13),
        ("ESCAPE", 27),
        ("HOME", 36),
        ("INSERT", 45),
        ("LEFT", 37),
        ("PGDN", 34),
        ("PGUP", 33),
        ("RIGHT", 39),
        ("SHIFT", 16),
        ("SPACE", 32),
        ("TAB", 9),
        ("UP", 38),
    ] {
        avm.define(k, n, Value::Number(c as f64), fl);
    }
    global(avm, "Key", Value::Object(k));
}

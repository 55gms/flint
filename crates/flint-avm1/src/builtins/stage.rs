//! Stage: width, height, scaleMode, align, showMenu, listeners.

use crate::builtins::{arg, global};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn width(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(h.stage_size().0))
}

fn height(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(h.stage_size().1))
}

macro_rules! prop {
    ($get:ident, $set:ident, $name:expr, $default:expr) => {
        fn $get(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
            let v = h.stage_prop($name);
            Ok(if v.is_empty() { $default } else { Value::from(v) })
        }
        fn $set(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
            let v = avm.to_string(h, &arg(args, 0))?;
            h.set_stage($name, &v);
            Ok(Value::Undefined)
        }
    };
}

prop!(get_scale_mode, set_scale_mode, "scaleMode", Value::str("showAll"));
prop!(get_align, set_align, "align", Value::str(""));

fn get_show_menu(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Bool(h.stage_prop("showMenu") != "false"))
}

fn set_show_menu(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let b = arg(args, 0).as_bool(avm.version);
    h.set_stage("showMenu", if b { "true" } else { "false" });
    Ok(Value::Undefined)
}

pub fn init(avm: &mut Avm1) {
    let s = avm.stage;
    avm.define_accessor(s, "width", width, None);
    avm.define_accessor(s, "height", height, None);
    avm.define_accessor(s, "scaleMode", get_scale_mode, Some(set_scale_mode));
    avm.define_accessor(s, "align", get_align, Some(set_align));
    avm.define_accessor(s, "showMenu", get_show_menu, Some(set_show_menu));
    global(avm, "Stage", Value::Object(s));
}

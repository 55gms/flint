//! Color: setRGB, getRGB, setTransform, getTransform on a target clip.

use crate::builtins::{arg, global};
use crate::object::{Kind, Native};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let target = avm.target_value(h, &arg(args, 0))?;
    if let Value::Object(o) = this {
        avm.heap.get_mut(o).kind = Kind::Native(Box::new(Native::Color { target }));
    }
    Ok(this)
}

fn target(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value) -> Option<crate::DisplayId> {
    match avm.native(this) {
        Some(Native::Color { target: Some(t) }) => Some(*t).filter(|t| h.alive(*t)),
        _ => None,
    }
}

fn set_rgb(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(t) = target(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let n = avm.to_number(h, &arg(args, 0))?;
    let c = crate::value::to_u32(n);
    let mut ct = h.color_transform(t);
    ct[0] = 0.0;
    ct[1] = 0.0;
    ct[2] = 0.0;
    ct[4] = ((c >> 16) & 0xff) as f64;
    ct[5] = ((c >> 8) & 0xff) as f64;
    ct[6] = (c & 0xff) as f64;
    h.set_color_transform(t, ct);
    Ok(Value::Undefined)
}

fn get_rgb(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(t) = target(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let ct = h.color_transform(t);
    let c = ((ct[4] as i32 & 0xff) << 16) | ((ct[5] as i32 & 0xff) << 8) | (ct[6] as i32 & 0xff);
    Ok(Value::Number(c as f64))
}

const KEYS: [(&str, usize, bool); 8] = [
    ("ra", 0, true),
    ("ga", 1, true),
    ("ba", 2, true),
    ("aa", 3, true),
    ("rb", 4, false),
    ("gb", 5, false),
    ("bb", 6, false),
    ("ab", 7, false),
];

fn set_transform(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(t) = target(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let Value::Object(src) = arg(args, 0) else {
        return Ok(Value::Undefined);
    };
    let mut ct = h.color_transform(t);
    for (k, i, pct) in KEYS {
        let a = avm.intern(k);
        if avm.has_property(h, src, a) {
            let v = avm.get(h, src, a)?;
            let n = avm.to_number(h, &v)?;
            if !n.is_nan() {
                ct[i] = if pct { n / 100.0 } else { n };
            }
        }
    }
    h.set_color_transform(t, ct);
    Ok(Value::Undefined)
}

fn get_transform(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(t) = target(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let ct = h.color_transform(t);
    let o = avm.new_object();
    for (k, i, pct) in KEYS {
        let v = if pct { ct[i] * 100.0 } else { ct[i] };
        avm.set_str(h, o, k, Value::Number(v))?;
    }
    Ok(Value::Object(o))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.color;
    let c = avm.new_class(construct, Some(construct), p);
    avm.define_fn(p, "setRGB", set_rgb);
    avm.define_fn(p, "getRGB", get_rgb);
    avm.define_fn(p, "setTransform", set_transform);
    avm.define_fn(p, "getTransform", get_transform);
    global(avm, "Color", Value::Object(c));
}

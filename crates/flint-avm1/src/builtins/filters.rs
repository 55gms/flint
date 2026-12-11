//! flash.filters.BlurFilter, and turning filter objects into SWF filters.

use crate::builtins::num;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn blur_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(this);
    };
    let bx = num(avm, h, args, 0)?;
    let by = num(avm, h, args, 1)?;
    let q = num(avm, h, args, 2)?;
    avm.set_str(h, o, "blurX", Value::Number(if bx.is_nan() { 4.0 } else { bx.clamp(0.0, 255.0) }))?;
    avm.set_str(h, o, "blurY", Value::Number(if by.is_nan() { 4.0 } else { by.clamp(0.0, 255.0) }))?;
    avm.set_str(h, o, "quality", Value::Number(if q.is_nan() { 1.0 } else { q.clamp(0.0, 15.0).floor() }))?;
    Ok(this)
}

fn blur_clone(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    clone_filter(avm, h, &this)
}

fn is_blur(avm: &Avm1, v: &Value) -> bool {
    let Value::Object(o) = v else {
        return false;
    };
    let target = avm.protos.blur_filter;
    let mut cur = avm.heap.get(*o).proto;
    for _ in 0..64 {
        match cur {
            Some(p) if p == target => return true,
            Some(p) => cur = avm.heap.get(p).proto,
            None => return false,
        }
    }
    false
}

fn field(avm: &mut Avm1, h: &mut dyn Avm1Host, o: flint_heap::ObjRef, k: &str, d: f64) -> Res<f64> {
    let v = avm.get_str(h, o, k)?;
    let n = avm.to_number(h, &v)?;
    Ok(if n.is_nan() { d } else { n })
}

/// A copy of a filter object (the `filters` property hands out copies).
pub fn clone_filter(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<Value> {
    if !is_blur(avm, v) {
        return Ok(v.clone());
    }
    let Value::Object(src) = v else {
        return Ok(v.clone());
    };
    let p = avm.protos.blur_filter;
    let o = avm.alloc(Some(p), crate::object::Kind::Plain);
    for k in ["blurX", "blurY", "quality"] {
        let x = avm.get_str(h, *src, k)?;
        avm.set_str(h, o, k, x)?;
    }
    Ok(Value::Object(o))
}

/// The SWF filter for a filter object, if it is one Flint knows.
pub fn to_swf(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<Option<flint_swf::Filter>> {
    if !is_blur(avm, v) {
        return Ok(None);
    }
    let Value::Object(o) = v else {
        return Ok(None);
    };
    let bx = field(avm, h, *o, "blurX", 4.0)?;
    let by = field(avm, h, *o, "blurY", 4.0)?;
    let q = field(avm, h, *o, "quality", 1.0)?;
    Ok(Some(flint_swf::Filter::Blur { blur_x: bx as f32, blur_y: by as f32, passes: q.clamp(0.0, 15.0) as u8 }))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.blur_filter;
    let c = avm.new_class(blur_construct, Some(blur_construct), p);
    avm.define_fn(p, "clone", blur_clone);
    let ns = crate::builtins::geom::package(avm, "filters");
    avm.define(ns, "BlurFilter", Value::Object(c), 0);
}

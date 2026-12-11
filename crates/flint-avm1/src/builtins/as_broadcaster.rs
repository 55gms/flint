//! AsBroadcaster: initialize, addListener, removeListener,
//! broadcastMessage.

use crate::builtins::{arg, global};
use crate::object::DONT_ENUM;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn listeners(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value) -> Res<Option<flint_heap::ObjRef>> {
    let Value::Object(o) = this else {
        return Ok(None);
    };
    let l = avm.get_str(h, *o, "_listeners")?;
    Ok(match l {
        Value::Object(a) if avm.array_items(&Value::Object(a)).is_some() => Some(a),
        _ => None,
    })
}

pub fn add_listener(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(l) = listeners(avm, h, &this)? else {
        return Ok(Value::Bool(false));
    };
    let x = arg(args, 0);
    if let crate::object::Kind::Array(v) = &mut avm.heap.get_mut(l).kind {
        if !v.iter().any(|e| e.strict_eq(&x)) {
            v.push(x);
        }
    }
    Ok(Value::Bool(true))
}

pub fn remove_listener(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(l) = listeners(avm, h, &this)? else {
        return Ok(Value::Bool(false));
    };
    let x = arg(args, 0);
    if let crate::object::Kind::Array(v) = &mut avm.heap.get_mut(l).kind {
        if let Some(i) = v.iter().position(|e| e.strict_eq(&x)) {
            v.remove(i);
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

pub fn broadcast_message(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(l) = listeners(avm, h, &this)? else {
        return Ok(Value::Undefined);
    };
    let name = match args.first() {
        Some(v) => avm.to_string(h, v)?,
        None => return Ok(Value::Undefined),
    };
    let a = avm.intern(&name);
    let list = avm.array_items(&Value::Object(l)).unwrap_or_default();
    let rest = &args[1..];
    for x in &list {
        let f = avm.get_member(h, x, a)?;
        if avm.is_function(&f) {
            avm.call(h, f, x.clone(), rest)?;
        }
    }
    Ok(Value::Bool(!list.is_empty()))
}

/// Makes `o` a broadcaster.
pub fn make_broadcaster(avm: &mut Avm1, o: flint_heap::ObjRef) {
    let arr = avm.new_array(Vec::new());
    avm.define(o, "_listeners", Value::Object(arr), DONT_ENUM);
    let g = avm.global;
    let ab = match avm.get_own(g, "AsBroadcaster") {
        Some(Value::Object(o)) => Some(o),
        _ => None,
    };
    for n in ["addListener", "removeListener", "broadcastMessage"] {
        let f = ab.and_then(|ab| avm.get_own(ab, n));
        match f {
            Some(f) => avm.define(o, n, f, DONT_ENUM),
            None => {
                let f = match n {
                    "addListener" => add_listener as crate::NativeFn,
                    "removeListener" => remove_listener,
                    _ => broadcast_message,
                };
                avm.define_fn(o, n, f);
            }
        }
    }
}

fn initialize(avm: &mut Avm1, _h: &mut dyn Avm1Host, _this: Value, args: &[Value]) -> Res<Value> {
    if let Some(Value::Object(o)) = args.first() {
        make_broadcaster(avm, *o);
    }
    Ok(Value::Undefined)
}

fn ctor(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(this)
}

pub fn init(avm: &mut Avm1) {
    let p = avm.new_object();
    let c = avm.new_class(ctor, None, p);
    avm.define_fn(c, "initialize", initialize);
    avm.define_fn(c, "addListener", add_listener);
    avm.define_fn(c, "removeListener", remove_listener);
    avm.define_fn(c, "broadcastMessage", broadcast_message);
    global(avm, "AsBroadcaster", Value::Object(c));
    for o in [avm.key, avm.mouse, avm.stage, avm.selection] {
        make_broadcaster(avm, o);
    }
}

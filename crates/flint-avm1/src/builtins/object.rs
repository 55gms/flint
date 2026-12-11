//! Object and its prototype, plus ASSetPropFlags.

use crate::builtins::{arg, global};
use crate::object::{DONT_DELETE, DONT_ENUM, Kind, Prop, READ_ONLY};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn object_call(avm: &mut Avm1, _h: &mut dyn Avm1Host, _this: Value, args: &[Value]) -> Res<Value> {
    let v = arg(args, 0);
    Ok(match avm.to_object(&v) {
        Some(o) => Value::Object(o),
        None => Value::Object(avm.new_object()),
    })
}

fn object_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    if let Some(v) = args.first() {
        if !v.is_nullish() {
            return object_call(avm, h, this, args);
        }
    }
    Ok(this)
}

fn to_string(avm: &mut Avm1, _h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::str(if avm.is_function(&this) { "[type Function]" } else { "[object Object]" }))
}

fn value_of(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(this)
}

fn has_own_property(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Bool(false));
    };
    let n = avm.to_string(h, &arg(args, 0))?;
    let a = avm.intern(&n);
    Ok(Value::Bool(avm.has_own(o, a)))
}

fn is_property_enumerable(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Bool(false));
    };
    let n = avm.to_string(h, &arg(args, 0))?;
    let a = avm.intern(&n);
    let ci = avm.ci();
    let ob = avm.heap.get(o);
    let r = ob.props.get(&avm.shapes, &avm.atoms, a, ci).is_some_and(|p| p.flags & DONT_ENUM == 0);
    Ok(Value::Bool(r))
}

fn is_prototype_of(avm: &mut Avm1, _h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let (Value::Object(p), Value::Object(o)) = (this, arg(args, 0)) else {
        return Ok(Value::Bool(false));
    };
    let mut cur = avm.heap.get(o).proto;
    for _ in 0..256 {
        match cur {
            Some(c) if c == p => return Ok(Value::Bool(true)),
            Some(c) => cur = avm.heap.get(c).proto,
            None => break,
        }
    }
    Ok(Value::Bool(false))
}

fn add_property(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Bool(false));
    };
    let n = avm.to_string(h, &arg(args, 0))?;
    let get = arg(args, 1);
    let set = arg(args, 2);
    if n.is_empty() || !avm.is_function(&get) {
        return Ok(Value::Bool(false));
    }
    let set = if avm.is_function(&set) { set } else { Value::Undefined };
    let a = avm.intern(&n);
    let ci = avm.ci();
    let Avm1 { heap, shapes, atoms, .. } = avm;
    let ob = heap.get_mut(o);
    let prop = Prop { value: Value::Undefined, flags: 0, accessor: Some(Box::new((get, set))) };
    if let Some(i) = ob.props.find(shapes, atoms, a, ci) {
        if let Some(p) = ob.props.slot_mut(i) {
            let flags = p.flags;
            *p = prop;
            p.flags = flags;
        }
    } else {
        ob.props.add(shapes, atoms, a, prop);
    }
    Ok(Value::Bool(true))
}

fn watch(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Bool(false));
    };
    let n = avm.to_string(h, &arg(args, 0))?;
    let cb = arg(args, 1);
    if !avm.is_function(&cb) {
        return Ok(Value::Bool(false));
    }
    let a = avm.intern(&n);
    let w = &mut avm.heap.get_mut(o).watchers;
    w.retain(|(x, _, _)| *x != a);
    w.push((a, cb, arg(args, 2)));
    Ok(Value::Bool(true))
}

fn unwatch(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Bool(false));
    };
    let n = avm.to_string(h, &arg(args, 0))?;
    let a = avm.intern(&n);
    let w = &mut avm.heap.get_mut(o).watchers;
    let before = w.len();
    w.retain(|(x, _, _)| *x != a);
    Ok(Value::Bool(w.len() != before))
}

fn register_class(avm: &mut Avm1, h: &mut dyn Avm1Host, _this: Value, args: &[Value]) -> Res<Value> {
    let n = avm.to_string(h, &arg(args, 0))?;
    match arg(args, 1) {
        Value::Object(c) => {
            avm.registered.insert(n.to_string(), c);
        }
        _ => {
            avm.registered.remove(&*n);
        }
    }
    Ok(Value::Bool(true))
}

/// ASSetPropFlags(obj, props, set, clear): props is null (all), a comma
/// list or an array of names.
pub fn as_set_prop_flags(avm: &mut Avm1, h: &mut dyn Avm1Host, _this: Value, args: &[Value]) -> Res<Value> {
    let Value::Object(o) = arg(args, 0) else {
        return Ok(Value::Undefined);
    };
    let set = avm.to_i32(h, &arg(args, 2))? as u32;
    let clear = if args.len() > 3 { avm.to_i32(h, &arg(args, 3))? as u32 } else { 0 };
    let names: Option<Vec<String>> = match arg(args, 1) {
        Value::Null | Value::Undefined => None,
        v @ Value::Object(_) if avm.array_items(&v).is_some() => {
            let items = avm.array_items(&v).unwrap();
            let mut out = Vec::new();
            for i in items {
                out.push(avm.to_string(h, &i)?.to_string());
            }
            Some(out)
        }
        v => {
            let s = avm.to_string(h, &v)?;
            Some(s.split(',').map(|x| x.to_string()).collect())
        }
    };
    let mask = (DONT_ENUM | DONT_DELETE | READ_ONLY) as u32;
    let apply = |f: u8| -> u8 { ((f as u32 & !(clear & mask)) | (set & mask)) as u8 };
    let ci = avm.ci();
    match names {
        None => {
            for p in avm.heap.get_mut(o).props.values_mut() {
                p.flags = apply(p.flags);
            }
        }
        Some(list) => {
            for n in list {
                let a = avm.intern(&n);
                let Avm1 { heap, shapes, atoms, .. } = &mut *avm;
                if let Some(p) = heap.get_mut(o).props.get_mut(shapes, atoms, a, ci) {
                    p.flags = apply(p.flags);
                }
            }
        }
    }
    Ok(Value::Undefined)
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.object;
    let ctor = avm.new_class(object_call, Some(object_construct), p);
    avm.define_fn(p, "toString", to_string);
    avm.define_fn(p, "toLocaleString", to_string);
    avm.define_fn(p, "valueOf", value_of);
    avm.define_fn(p, "hasOwnProperty", has_own_property);
    avm.define_fn(p, "isPropertyEnumerable", is_property_enumerable);
    avm.define_fn(p, "isPrototypeOf", is_prototype_of);
    avm.define_fn(p, "addProperty", add_property);
    avm.define_fn(p, "watch", watch);
    avm.define_fn(p, "unwatch", unwatch);
    avm.define_fn(ctor, "registerClass", register_class);
    global(avm, "Object", Value::Object(ctor));
    let f = avm.new_native(as_set_prop_flags);
    global(avm, "ASSetPropFlags", Value::Object(f));
    let _ = Kind::Plain;
}

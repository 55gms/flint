//! Function.prototype.call and apply.

use crate::builtins::{arg, global};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn call(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let t = match arg(args, 0) {
        Value::Undefined | Value::Null => Value::Undefined,
        v => v,
    };
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    avm.call(h, this, t, rest)
}

fn apply(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let t = match arg(args, 0) {
        Value::Undefined | Value::Null => Value::Undefined,
        v => v,
    };
    let list = match arg(args, 1) {
        v @ Value::Object(_) => match avm.array_items(&v) {
            Some(items) => items,
            None => {
                let Value::Object(o) = v else { unreachable!() };
                let n = avm.get_str(h, o, "length")?;
                let n = avm.to_i32(h, &n)?.max(0) as usize;
                let mut out = Vec::with_capacity(n.min(4096));
                for i in 0..n.min(65536) {
                    out.push(avm.get_str(h, o, &i.to_string())?);
                }
                out
            }
        },
        _ => Vec::new(),
    };
    avm.call(h, this, t, &list)
}

fn to_string(_: &mut Avm1, _: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::str("[type Function]"))
}

fn function_ctor(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    Ok(args.first().cloned().unwrap_or(this))
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.function;
    let ctor = avm.new_class(function_ctor, None, p);
    avm.define_fn(p, "call", call);
    avm.define_fn(p, "apply", apply);
    avm.define_fn(p, "toString", to_string);
    global(avm, "Function", Value::Object(ctor));
}

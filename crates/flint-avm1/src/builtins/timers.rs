//! setInterval, clearInterval, setTimeout, clearTimeout.

use crate::builtins::{arg, global};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res, Timer};

fn add(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], once: bool) -> Res<Value> {
    let first = arg(args, 0);
    let (f, this, method, rest) = if avm.is_function(&first) {
        (first, Value::Undefined, None, 1)
    } else if let Value::Object(_) = first {
        let name = avm.to_string(h, &arg(args, 1))?;
        let a = avm.intern(&name);
        (Value::Undefined, first, Some(a), 2)
    } else {
        return Ok(Value::Undefined);
    };
    let interval = match args.get(rest) {
        Some(v) => avm.to_number(h, v)?,
        None => return Ok(Value::Undefined),
    };
    let interval = if interval.is_finite() { interval.max(0.0) } else { 0.0 };
    // Flash runs intervals at most about every 10 ms.
    let interval = if once { interval } else { interval.max(10.0) };
    let extra = args.get(rest + 1..).map(|a| a.to_vec()).unwrap_or_default();
    let now = h.now_ms();
    let id = avm.add_timer(Timer { id: 0, f, this, method, args: extra, interval, next: now + interval, once });
    Ok(Value::Number(id as f64))
}

fn set_interval(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    add(avm, h, args, false)
}

fn set_timeout(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    add(avm, h, args, true)
}

fn clear(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    if let Some(v) = args.first() {
        let id = avm.to_number(h, v)?;
        if id.is_finite() {
            let id = id as u32;
            avm.timers.retain(|t| t.id != id);
        }
    }
    Ok(Value::Undefined)
}

pub fn init(avm: &mut Avm1) {
    for (n, f) in [
        ("setInterval", set_interval as crate::NativeFn),
        ("setTimeout", set_timeout),
        ("clearInterval", clear),
        ("clearTimeout", clear),
    ] {
        let fo = avm.new_native(f);
        global(avm, n, Value::Object(fo));
    }
}

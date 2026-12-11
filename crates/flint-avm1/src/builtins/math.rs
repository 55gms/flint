//! Math.

use crate::builtins::{arg, global};
use crate::object::{DONT_DELETE, DONT_ENUM, READ_ONLY};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

fn num(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize) -> Res<f64> {
    match args.get(i) {
        Some(v) => avm.to_number(h, v),
        None => Ok(f64::NAN),
    }
}

macro_rules! unary {
    ($name:ident, $f:expr) => {
        fn $name(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
            let x = num(avm, h, args, 0)?;
            let f: fn(f64) -> f64 = $f;
            Ok(Value::Number(f(x)))
        }
    };
}

unary!(abs, f64::abs);
unary!(acos, f64::acos);
unary!(asin, f64::asin);
unary!(atan, f64::atan);
unary!(ceil, f64::ceil);
unary!(cos, f64::cos);
unary!(exp, f64::exp);
unary!(floor, f64::floor);
unary!(log, f64::ln);
unary!(sin, f64::sin);
unary!(sqrt, f64::sqrt);
unary!(tan, f64::tan);
unary!(round, |x| (x + 0.5).floor());

fn atan2(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let y = num(avm, h, args, 0)?;
    let x = num(avm, h, args, 1)?;
    Ok(Value::Number(y.atan2(x)))
}

fn pow(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let x = num(avm, h, args, 0)?;
    let y = num(avm, h, args, 1)?;
    Ok(Value::Number(x.powf(y)))
}

fn max(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let mut r = f64::NEG_INFINITY;
    for v in args {
        let x = avm.to_number(h, v)?;
        if x.is_nan() {
            return Ok(Value::Number(f64::NAN));
        }
        if x > r {
            r = x;
        }
    }
    Ok(Value::Number(r))
}

fn min(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let mut r = f64::INFINITY;
    for v in args {
        let x = avm.to_number(h, v)?;
        if x.is_nan() {
            return Ok(Value::Number(f64::NAN));
        }
        if x < r {
            r = x;
        }
    }
    Ok(Value::Number(r))
}

fn random(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(h.random()))
}

pub fn init(avm: &mut Avm1) {
    let m = avm.new_object();
    for (n, f) in [
        ("abs", abs as crate::NativeFn),
        ("acos", acos),
        ("asin", asin),
        ("atan", atan),
        ("atan2", atan2),
        ("ceil", ceil),
        ("cos", cos),
        ("exp", exp),
        ("floor", floor),
        ("log", log),
        ("max", max),
        ("min", min),
        ("pow", pow),
        ("random", random),
        ("round", round),
        ("sin", sin),
        ("sqrt", sqrt),
        ("tan", tan),
    ] {
        avm.define_fn(m, n, f);
    }
    let fl = DONT_ENUM | DONT_DELETE | READ_ONLY;
    for (n, v) in [
        ("E", std::f64::consts::E),
        ("LN10", std::f64::consts::LN_10),
        ("LN2", std::f64::consts::LN_2),
        ("LOG10E", std::f64::consts::LOG10_E),
        ("LOG2E", std::f64::consts::LOG2_E),
        ("PI", std::f64::consts::PI),
        ("SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
        ("SQRT2", std::f64::consts::SQRT_2),
    ] {
        avm.define(m, n, Value::Number(v), fl);
    }
    global(avm, "Math", Value::Object(m));
    let _ = arg;
}

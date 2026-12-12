//! Math.

use crate::natives::Pack;
use crate::value::Value;
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class Math final
 c E:Number=2.718281828459045 LN10:Number=2.302585092994046 LN2:Number=0.6931471805599453
 c LOG10E:Number=0.4342944819032518 LOG2E:Number=1.4426950408889634 PI:Number=3.141592653589793
 c SQRT1_2:Number=0.7071067811865476 SQRT2:Number=1.4142135623730951
 sm abs:Number acos:Number asin:Number atan:Number atan2:Number ceil:Number cos:Number exp:Number floor:Number
 sm log:Number max:Number min:Number pow:Number random:Number round:Number sin:Number sqrt:Number tan:Number
",
    fns: &[
        ("Math.abs", abs),
        ("Math.acos", acos),
        ("Math.asin", asin),
        ("Math.atan", atan),
        ("Math.atan2", atan2),
        ("Math.ceil", ceil),
        ("Math.cos", cos),
        ("Math.exp", exp),
        ("Math.floor", floor),
        ("Math.log", log),
        ("Math.max", max),
        ("Math.min", min),
        ("Math.pow", pow),
        ("Math.random", random),
        ("Math.round", round),
        ("Math.sin", sin),
        ("Math.sqrt", sqrt),
        ("Math.tan", tan),
    ],
    allocs: &[],
};

macro_rules! one {
    ($($n:ident $f:expr;)*) => {
        $(pub fn $n(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
            let f: fn(f64) -> f64 = $f;
            let x = cx.num(a, 0, f64::NAN)?;
            Ok(Value::Number(f(x)))
        })*
    };
}

one! {
    abs f64::abs;
    acos f64::acos;
    asin f64::asin;
    atan f64::atan;
    ceil f64::ceil;
    cos f64::cos;
    exp f64::exp;
    floor f64::floor;
    log f64::ln;
    sin f64::sin;
    sqrt f64::sqrt;
    tan f64::tan;
}

pub fn round(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let x = cx.num(a, 0, f64::NAN)?;
    Ok(Value::Number((x + 0.5).floor()))
}

pub fn atan2(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let (y, x) = (cx.num(a, 0, f64::NAN)?, cx.num(a, 1, f64::NAN)?);
    Ok(Value::Number(y.atan2(x)))
}

pub fn pow(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let (x, y) = (cx.num(a, 0, f64::NAN)?, cx.num(a, 1, f64::NAN)?);
    let v = if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) {
        f64::NAN
    } else if y.fract() == 0.0 && y.abs() <= 64.0 {
        x.powi(y as i32)
    } else {
        x.powf(y)
    };
    Ok(Value::Number(v))
}

pub fn random(cx: &mut Cx, _: &Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(cx.host.random()))
}

fn pick(cx: &mut Cx, a: &[Value], start: f64, f: fn(f64, f64) -> bool) -> Res<Value> {
    let mut m = start;
    for v in a {
        let x = cx.to_num(v)?;
        if x.is_nan() {
            return Ok(Value::Number(f64::NAN));
        }
        if f(x, m) || (x == m && x == 0.0 && (x.is_sign_negative() == (start > 0.0))) {
            m = x;
        }
    }
    Ok(Value::Number(m))
}

pub fn max(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    pick(cx, a, f64::NEG_INFINITY, |x, m| x > m)
}

pub fn min(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    pick(cx, a, f64::INFINITY, |x, m| x < m)
}

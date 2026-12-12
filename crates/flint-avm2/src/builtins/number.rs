//! Number, int and uint. The three declare the same methods in the same
//! order: a value typed `Number` may be held as an `int`, and calls on it
//! go by position.

use crate::builtins::math;
use crate::builtins::object::value_of;
use crate::natives::Pack;
use crate::value::{Value, number_to_radix, number_to_string, to_i32, to_u32};
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class Number final
 m toString:String valueOf:Number toFixed:String toExponential:String toPrecision:String
 c MAX_VALUE:Number=1.7976931348623157e308 MIN_VALUE:Number=4.9406564584124654e-324 NaN:Number=NaN
 c POSITIVE_INFINITY:Number=inf NEGATIVE_INFINITY:Number=-inf length:int=1
 c E:Number=2.718281828459045 LN10:Number=2.302585092994046 LN2:Number=0.6931471805599453
 c LOG10E:Number=0.4342944819032518 LOG2E:Number=1.4426950408889634 PI:Number=3.141592653589793
 c SQRT1_2:Number=0.7071067811865476 SQRT2:Number=1.4142135623730951
 sm abs:Number acos:Number asin:Number atan:Number atan2:Number ceil:Number cos:Number exp:Number floor:Number
 sm log:Number max:Number min:Number pow:Number random:Number round:Number sin:Number sqrt:Number tan:Number
class int final
 m toString:String valueOf:int toFixed:String toExponential:String toPrecision:String
 c MAX_VALUE:int=2147483647 MIN_VALUE:int=-2147483648 length:int=1
class uint final
 m toString:String valueOf:uint toFixed:String toExponential:String toPrecision:String
 c MAX_VALUE:uint=4294967295 MIN_VALUE:uint=0 length:int=1
",
    fns: &[
        ("Number()", number),
        ("Number!", number),
        ("int()", int),
        ("int!", int),
        ("uint()", uint),
        ("uint!", uint),
        ("Number.toString", to_string),
        ("int.toString", to_string),
        ("uint.toString", to_string),
        ("Number.valueOf", value_of),
        ("int.valueOf", value_of),
        ("uint.valueOf", value_of),
        ("Number.toFixed", to_fixed),
        ("int.toFixed", to_fixed),
        ("uint.toFixed", to_fixed),
        ("Number.toExponential", to_exponential),
        ("int.toExponential", to_exponential),
        ("uint.toExponential", to_exponential),
        ("Number.toPrecision", to_precision),
        ("int.toPrecision", to_precision),
        ("uint.toPrecision", to_precision),
        ("Number.abs", math::abs),
        ("Number.acos", math::acos),
        ("Number.asin", math::asin),
        ("Number.atan", math::atan),
        ("Number.atan2", math::atan2),
        ("Number.ceil", math::ceil),
        ("Number.cos", math::cos),
        ("Number.exp", math::exp),
        ("Number.floor", math::floor),
        ("Number.log", math::log),
        ("Number.max", math::max),
        ("Number.min", math::min),
        ("Number.pow", math::pow),
        ("Number.random", math::random),
        ("Number.round", math::round),
        ("Number.sin", math::sin),
        ("Number.sqrt", math::sqrt),
        ("Number.tan", math::tan),
    ],
    allocs: &[],
};

fn number(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(Value::Number(cx.num(a, 0, 0.0)?))
}

fn int(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(Value::Int(to_i32(cx.num(a, 0, 0.0)?)))
}

fn uint(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    Ok(Value::Uint(to_u32(cx.num(a, 0, 0.0)?)))
}

fn to_string(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let r = cx.int(a, 0, 10)?;
    if !(2..=36).contains(&r) {
        return Err(cx.range_error(1003, &format!("The radix argument must be between 2 and 36; got {r}.")));
    }
    Ok(number_to_radix(this.prim_number(), r as u32).into())
}

/// Digits after the point, rounded half away from zero on the decimal
/// expansion as Flash does.
pub fn fixed(n: f64, digits: usize) -> String {
    if !n.is_finite() || n.abs() >= 1e21 {
        return number_to_string(n);
    }
    let s = format!("{:.*}", digits, n);
    // Rust rounds the exact binary value half to even; the exact value is
    // only ever a tie when it has few digits.
    let p = 10f64.powi(digits as i32);
    let scaled = (n.abs() * p).fract();
    let s = if scaled == 0.5 {
        let up = ((n.abs() * p).floor() + 1.0) / p;
        format!("{:.*}", digits, if n < 0.0 { -up } else { up })
    } else {
        s
    };
    if s.starts_with('-') && s.trim_start_matches(['-', '0', '.']).is_empty() { s[1..].to_string() } else { s }
}

fn to_fixed(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let d = cx.int(a, 0, 0)?;
    if !(0..=20).contains(&d) {
        return Err(cx.range_error(1002, "Number.toFixed has a range of 0 to 20. Number.toPrecision has a range of 1 to 21. Specified value is not within the expected range."));
    }
    Ok(fixed(this.prim_number(), d as usize).into())
}

fn exponential(n: f64, d: usize) -> String {
    let s = format!("{:.*e}", d, n);
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

fn to_exponential(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let n = this.prim_number();
    if !n.is_finite() {
        return Ok(number_to_string(n).into());
    }
    let d = cx.int(a, 0, 0)?.clamp(0, 20);
    Ok(exponential(n, d as usize).into())
}

fn to_precision(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let n = this.prim_number();
    let p = cx.int(a, 0, 0)?;
    if a.is_empty() || !n.is_finite() {
        return Ok(number_to_string(n).into());
    }
    if !(1..=21).contains(&p) {
        return Err(cx.range_error(1002, "Number.toFixed has a range of 0 to 20. Number.toPrecision has a range of 1 to 21. Specified value is not within the expected range."));
    }
    let e = if n == 0.0 { 0 } else { n.abs().log10().floor() as i32 };
    Ok(if e < -6 || e >= p { exponential(n, p as usize - 1) } else { fixed(n, (p - 1 - e).max(0) as usize) }.into())
}

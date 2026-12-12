//! AS3 values and the conversions that need no objects.

use flint_heap::ObjRef;

use crate::strs::AvmStr;

#[derive(Clone, Debug, Default)]
pub enum Value {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Int(i32),
    Uint(u32),
    Number(f64),
    Str(AvmStr),
    Obj(ObjRef),
}

impl From<f64> for Value {
    fn from(v: f64) -> Value {
        Value::Number(v)
    }
}
impl From<i32> for Value {
    fn from(v: i32) -> Value {
        Value::Int(v)
    }
}
impl From<u32> for Value {
    fn from(v: u32) -> Value {
        Value::Uint(v)
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Value {
        Value::Bool(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Value {
        Value::Str(v.into())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Value {
        Value::Str(v.into())
    }
}
impl From<AvmStr> for Value {
    fn from(v: AvmStr) -> Value {
        Value::Str(v)
    }
}
impl From<ObjRef> for Value {
    fn from(v: ObjRef) -> Value {
        Value::Obj(v)
    }
}
impl From<Option<ObjRef>> for Value {
    fn from(v: Option<ObjRef>) -> Value {
        v.map(Value::Obj).unwrap_or(Value::Null)
    }
}

impl Value {
    #[inline]
    pub fn obj(&self) -> Option<ObjRef> {
        match self {
            Value::Obj(o) => Some(*o),
            _ => None,
        }
    }

    #[inline]
    pub fn is_nullish(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }

    #[inline]
    pub fn is_numeric(&self) -> bool {
        matches!(self, Value::Int(_) | Value::Uint(_) | Value::Number(_))
    }

    /// The number, for numeric values.
    #[inline(always)]
    pub fn num(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Int(i) => Some(*i as f64),
            Value::Uint(u) => Some(*u as f64),
            _ => None,
        }
    }

    #[inline]
    pub fn truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Undefined | Value::Null => false,
            Value::Int(i) => *i != 0,
            Value::Uint(i) => *i != 0,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::Str(s) => !s.is_empty(),
            Value::Obj(_) => true,
        }
    }

    /// `ToNumber` for everything but objects.
    pub fn prim_number(&self) -> f64 {
        match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => *b as i32 as f64,
            Value::Int(i) => *i as f64,
            Value::Uint(u) => *u as f64,
            Value::Number(n) => *n,
            Value::Str(s) => str_to_number(s),
            Value::Obj(_) => f64::NAN,
        }
    }

    /// A `Number` result stored as `int` when it is one.
    pub fn from_index(n: usize) -> Value {
        if n <= i32::MAX as usize { Value::Int(n as i32) } else { Value::Number(n as f64) }
    }
}

#[inline]
pub fn to_i32(n: f64) -> i32 {
    let i = n as i32;
    if i as f64 == n {
        return i;
    }
    to_i32_slow(n)
}

fn to_i32_slow(n: f64) -> i32 {
    if !n.is_finite() {
        return 0;
    }
    let m = n.trunc() % 4294967296.0;
    let m = if m < 0.0 { m + 4294967296.0 } else { m };
    m as u32 as i32
}

#[inline]
pub fn to_u32(n: f64) -> u32 {
    to_i32(n) as u32
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{a0}' | '\u{feff}' | '\u{2028}' | '\u{2029}')
        || ('\u{2000}'..='\u{200b}').contains(&c)
        || c == '\u{3000}'
        || c == '\u{202f}'
        || c == '\u{205f}'
        || c == '\u{1680}'
}

pub fn str_to_number(s: &AvmStr) -> f64 {
    let t = s.to_utf8();
    let t = t.trim_matches(is_space).trim_matches('\0');
    if t.is_empty() {
        return 0.0;
    }
    let (neg, body) = match t.as_bytes()[0] {
        b'-' => (true, &t[1..]),
        b'+' => (false, &t[1..]),
        _ => (false, t),
    };
    if body.len() > 2 && (body.starts_with("0x") || body.starts_with("0X")) {
        let mut v = 0.0;
        for c in body[2..].chars() {
            match c.to_digit(16) {
                Some(d) => v = v * 16.0 + d as f64,
                None => return f64::NAN,
            }
        }
        return if neg { -v } else { v };
    }
    let n = match body {
        "Infinity" => f64::INFINITY,
        _ => match float_prefix(body) {
            Some((v, used)) if used == body.len() => v,
            _ => return f64::NAN,
        },
    };
    if neg { -n } else { n }
}

/// The longest decimal literal at the start of `s`: value and length.
fn float_prefix(s: &str) -> Option<(f64, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    let digits = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    let a = digits(i);
    let mut any = a > i;
    i = a;
    if i < b.len() && b[i] == b'.' {
        let f = digits(i + 1);
        if f > i + 1 || any {
            any |= f > i + 1;
            i = f;
        }
    }
    if !any {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut k = i + 1;
        if k < b.len() && (b[k] == b'+' || b[k] == b'-') {
            k += 1;
        }
        let e = digits(k);
        if e > k {
            i = e;
        }
    }
    let lit = s[..i].trim_end_matches('.');
    let v = if lit.is_empty() { 0.0 } else { lit.parse::<f64>().unwrap_or(f64::NAN) };
    Some((v, i))
}

pub fn parse_float(s: &AvmStr) -> f64 {
    let t = s.to_utf8();
    let t = t.trim_start_matches(is_space);
    let (neg, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let n = if body.starts_with("Infinity") { f64::INFINITY } else { float_prefix(body).map(|r| r.0).unwrap_or(f64::NAN) };
    if neg { -n } else { n }
}

pub fn parse_int(s: &AvmStr, radix: i32) -> f64 {
    let t = s.to_utf8();
    let t = t.trim_start_matches(is_space);
    let (neg, mut body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let mut radix = radix;
    if (radix == 0 || radix == 16) && (body.starts_with("0x") || body.starts_with("0X")) {
        body = &body[2..];
        radix = 16;
    }
    if radix == 0 {
        radix = 10;
    }
    if !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    let mut v = 0.0;
    let mut any = false;
    for c in body.chars() {
        match c.to_digit(radix as u32) {
            Some(d) => {
                v = v * radix as f64 + d as f64;
                any = true;
            }
            None => break,
        }
    }
    if !any {
        return f64::NAN;
    }
    if neg { -v } else { v }
}

/// The shortest decimal that reads back as `n`, as ECMAScript prints it.
pub fn number_to_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if n == 0.0 {
        return "0".into();
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return (n as i64).to_string();
    }
    let e = format!("{:e}", n.abs());
    let (mant, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let sign = if n < 0.0 { "-" } else { "" };
    let body = if exp >= 21 || exp < -7 {
        let (h, t) = digits.split_at(1);
        let es = if exp < 0 { format!("e-{}", -exp) } else { format!("e+{exp}") };
        if t.is_empty() { format!("{h}{es}") } else { format!("{h}.{t}{es}") }
    } else if exp < 0 {
        format!("0.{}{}", "0".repeat((-exp - 1) as usize), digits)
    } else if k <= exp + 1 {
        format!("{digits}{}", "0".repeat((exp + 1 - k) as usize))
    } else {
        let (h, t) = digits.split_at((exp + 1) as usize);
        format!("{h}.{t}")
    };
    format!("{sign}{body}")
}

pub fn number_to_radix(n: f64, radix: u32) -> String {
    if radix == 10 || !n.is_finite() {
        return number_to_string(n);
    }
    let neg = n < 0.0;
    let mut v = n.abs().trunc();
    if v == 0.0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while v >= 1.0 && out.len() < 1100 {
        let d = (v % radix as f64) as u32;
        out.push(char::from_digit(d, radix).unwrap_or('0'));
        v = (v / radix as f64).trunc();
    }
    if neg {
        out.push('-');
    }
    out.iter().rev().collect()
}

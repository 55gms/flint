//! AVM1 values and the conversions that need no object access.
//! Number formatting and parsing follow Flash Player's AVM1 (Ruffle's
//! `avm1/value.rs` notes were the reference for its quirks).

use std::rc::Rc;

use flint_heap::ObjRef;

/// Strings are shared and immutable.
pub type AvmStr = Rc<str>;

#[derive(Debug, Clone, Default)]
pub enum Value {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(AvmStr),
    Object(ObjRef),
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::String(Rc::from(s))
    }

    pub fn as_object(&self) -> Option<ObjRef> {
        match self {
            Value::Object(o) => Some(*o),
            _ => None,
        }
    }

    pub fn is_primitive(&self) -> bool {
        !matches!(self, Value::Object(_))
    }

    pub fn is_nullish(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }

    /// Boolean conversion (needs no objects).
    pub fn as_bool(&self, version: u8) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Number(n) => !n.is_nan() && *n != 0.0,
            Value::String(s) => {
                if version >= 7 {
                    !s.is_empty()
                } else {
                    let n = string_to_f64(s, version);
                    !n.is_nan() && n != 0.0
                }
            }
            Value::Object(_) => true,
            Value::Undefined | Value::Null => false,
        }
    }

    /// ToNumber of a primitive (objects give NaN; the caller unboxes them).
    pub fn primitive_number(&self, version: u8) -> f64 {
        match self {
            Value::Undefined | Value::Null if version < 7 => 0.0,
            Value::Bool(b) => *b as u8 as f64,
            Value::Number(n) => *n,
            Value::String(s) => string_to_f64(s, version),
            Value::Object(_) if version < 5 => 0.0,
            _ => f64::NAN,
        }
    }

    /// Identity, as `===` sees it (NaN is never equal).
    pub fn strict_eq(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Object(a), Value::Object(b)) => a == b,
            _ => false,
        }
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Value::Number(n)
    }
}
impl From<i32> for Value {
    fn from(n: i32) -> Self {
        Value::Number(n as f64)
    }
}
impl From<u32> for Value {
    fn from(n: u32) -> Self {
        Value::Number(n as f64)
    }
}
impl From<usize> for Value {
    fn from(n: usize) -> Self {
        Value::Number(n as f64)
    }
}
impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::String(Rc::from(s))
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::String(Rc::from(s))
    }
}
impl From<AvmStr> for Value {
    fn from(s: AvmStr) -> Self {
        Value::String(s)
    }
}
impl From<ObjRef> for Value {
    fn from(o: ObjRef) -> Self {
        Value::Object(o)
    }
}

/// ECMA ToInt32.
pub fn to_i32(n: f64) -> i32 {
    if !n.is_finite() {
        return 0;
    }
    let n = n.trunc();
    if n >= i32::MIN as f64 && n <= i32::MAX as f64 {
        return n as i32;
    }
    (n.rem_euclid(4294967296.0) as u64 as u32) as i32
}

pub fn to_u32(n: f64) -> u32 {
    to_i32(n) as u32
}

pub fn to_u16(n: f64) -> u16 {
    to_i32(n) as u16
}

/// `value * 10^exp` by repeated multiplication or division, as Flash does.
fn decimal_shift(mut value: f64, exp: i32) -> f64 {
    let mut base: f64 = 10.0;
    if exp > 0 {
        let mut e = exp;
        while e > 0 {
            if e & 1 != 0 {
                value *= base;
            }
            e >>= 1;
            base *= base;
        }
    } else {
        let mut e = exp.unsigned_abs();
        while e > 0 {
            if e & 1 != 0 {
                value /= base;
            }
            e >>= 1;
            base *= base;
        }
    }
    value
}

/// Number to string as AVM1 prints it: 15 significant digits, exponent
/// form below 1e-5 and from 1e15 up, ties away from zero.
pub fn f64_to_string(mut n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n == f64::INFINITY {
        return "Infinity".into();
    }
    if n == f64::NEG_INFINITY {
        return "-Infinity".into();
    }
    if n == 0.0 {
        return "0".into();
    }
    if (-2147483648.0..=2147483647.0).contains(&n) && n.fract() == 0.0 {
        return (n as i32).to_string();
    }
    let mut buf: Vec<u8> = Vec::with_capacity(25);
    let negative = n < 0.0;
    if negative {
        n = -n;
        buf.push(b'-');
    }
    let mut exp2: i32 = ((n.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    if exp2 == -1023 {
        let m = n * 1.801439850948198e16;
        exp2 = ((m.to_bits() >> 52) & 0x7ff) as i32 - 1023 - 54;
    }
    const LOG10_2: f64 = 0.301029995663981;
    let mut exp = (exp2 as f64 * LOG10_2).round() as i32;
    let mut mantissa = decimal_shift(n, -exp);
    if mantissa as i32 == 0 {
        exp -= 1;
        mantissa = decimal_shift(n, -exp);
    }
    if mantissa as i32 >= 10 {
        exp += 1;
        mantissa = decimal_shift(n, -exp);
    }
    let mut digit = || {
        let d = mantissa as i32;
        mantissa -= d as f64;
        mantissa *= 10.0;
        b'0' + d.clamp(0, 9) as u8
    };
    const PLACES: i32 = 15;
    match exp {
        15.. => {
            let d = digit();
            buf.extend([d, b'.']);
            for _ in 0..PLACES - 1 {
                buf.push(digit());
            }
        }
        0..=14 => {
            buf.push(b'0');
            for _ in 0..=exp {
                buf.push(digit());
            }
            buf.push(b'.');
            for _ in 0..PLACES - exp - 1 {
                buf.push(digit());
            }
            exp = 0;
        }
        -5..=-1 => {
            buf.extend_from_slice(b"00.");
            buf.resize(buf.len() + (-exp) as usize - 1, b'0');
            for _ in 0..PLACES {
                buf.push(digit());
            }
            exp = 0;
        }
        _ => {
            buf.push(b'0');
            let d = digit();
            if d != b'0' {
                buf.push(d);
            }
            buf.push(b'.');
            for _ in 0..PLACES - 1 {
                buf.push(digit());
            }
        }
    }
    if digit() >= b'5' {
        for c in buf.iter_mut().rev() {
            if *c == b'9' {
                *c = b'0';
            } else if *c >= b'0' {
                *c += 1;
                break;
            }
        }
    }
    while buf.last() == Some(&b'0') {
        buf.pop();
    }
    if buf.last() == Some(&b'.') {
        buf.pop();
    }
    let mut start = 0;
    if exp != 0 {
        let pos = buf.iter().position(|&c| c != b'0').unwrap_or(buf.len());
        if pos != 0 {
            buf.drain(..pos);
        }
        if buf.is_empty() {
            buf.push(b'1');
            exp += 1;
        } else {
            let pos = buf.iter().rposition(|&c| c != b'0').unwrap_or_default();
            if pos == 0 {
                exp += buf.len() as i32 - 1;
                buf.truncate(1);
            }
        }
        buf.extend_from_slice(format!("e{exp:+}").as_bytes());
    }
    let i = if negative { 1 } else { 0 };
    if buf.get(i) == Some(&b'0') && buf.get(i + 1) != Some(&b'.') {
        if i > 0 {
            buf[i] = buf[i - 1];
        }
        start = 1;
    }
    String::from_utf8_lossy(&buf[start..]).into_owned()
}

/// Number to string in another radix (Number.prototype.toString(radix)).
pub fn f64_to_radix(n: f64, radix: u32) -> String {
    if radix == 10 || !(2..=36).contains(&radix) {
        return f64_to_string(n);
    }
    if !n.is_finite() {
        return f64_to_string(n);
    }
    let mut v = to_i32(n) as i64;
    if v == 0 {
        return "0".into();
    }
    let neg = v < 0;
    v = v.abs();
    let mut out = Vec::new();
    while v > 0 {
        let d = (v % radix as i64) as u32;
        out.push(std::char::from_digit(d, radix).unwrap_or('0'));
        v /= radix as i64;
    }
    if neg {
        out.push('-');
    }
    out.iter().rev().collect()
}

fn trim_start_ws(s: &str) -> &str {
    s.trim_start_matches([' ', '\t', '\n', '\r', '\u{000b}', '\u{000c}'])
}

/// parseFloat and Number(): `strict` rejects trailing garbage.
pub fn parse_float_impl(s: &str, strict: bool) -> f64 {
    let s = trim_start_ws(s);
    let b = s.as_bytes();
    let mut i = 0;
    let negative = match b.first() {
        Some(b'-') => {
            i = 1;
            true
        }
        Some(b'+') => {
            i = 1;
            false
        }
        _ => false,
    };
    let after_sign = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut exp = (i - after_sign) as i32 - 1;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i == after_sign || (i == after_sign + 1 && b[after_sign] == b'.') {
        return f64::NAN;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        let eneg = match b.get(i) {
            Some(b'-') => {
                i += 1;
                true
            }
            Some(b'+') => {
                i += 1;
                false
            }
            _ => false,
        };
        let mut e: i32 = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            e = e.wrapping_mul(10).wrapping_add((b[i] - b'0') as i32);
            i += 1;
        }
        exp = exp.wrapping_add(if eneg { e.wrapping_neg() } else { e });
    }
    if strict && i < b.len() {
        return f64::NAN;
    }
    let mut result = 0.0;
    for &c in &b[after_sign..] {
        if c.is_ascii_digit() {
            result += decimal_shift((c - b'0') as f64, exp);
            exp = exp.wrapping_sub(1);
        } else if c == b'.' {
        } else {
            break;
        }
    }
    if negative { -result } else { result }
}

/// String to number for the given SWF version.
pub fn string_to_f64(s: &str, version: u8) -> f64 {
    if version >= 6 {
        let body = s.strip_prefix(['+', '-']).unwrap_or(s);
        if let Some(rest) = body.strip_prefix('0') {
            if rest.starts_with(['x', 'X']) {
                // Flash fails to skip a hex prefix after a sign.
                if body.len() != s.len() {
                    return f64::NAN;
                }
                return match i64::from_str_radix(&rest[1..], 16) {
                    Ok(v) if !rest[1..].is_empty() => v as i32 as f64,
                    _ => f64::NAN,
                };
            }
            if !rest.is_empty() && rest.bytes().all(|c| (b'0'..=b'7').contains(&c)) {
                let neg = s.starts_with('-');
                return match i64::from_str_radix(rest, 8) {
                    Ok(v) => {
                        let v = v as i32 as f64;
                        if neg { -v } else { v }
                    }
                    Err(_) => f64::NAN,
                };
            }
        }
    }
    if s.is_empty() {
        return if version >= 5 { f64::NAN } else { 0.0 };
    }
    let strict = version >= 5;
    let r = parse_float_impl(s, strict);
    if !strict && r.is_nan() { 0.0 } else { r }
}

/// parseInt(s, radix).
pub fn parse_int(s: &str, radix: Option<i32>) -> f64 {
    let s = trim_start_ws(s);
    let (neg, mut body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut radix = radix.unwrap_or(0);
    if radix != 0 && !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    if radix == 0 || radix == 16 {
        if body.starts_with("0x") || body.starts_with("0X") {
            body = &body[2..];
            radix = 16;
        } else if radix == 0 {
            radix = if body.starts_with('0') && body.len() > 1 && body.bytes().all(|c| (b'0'..=b'7').contains(&c)) {
                8
            } else {
                10
            };
        }
    }
    let mut result = 0.0f64;
    let mut any = false;
    for c in body.chars() {
        match c.to_digit(radix as u32) {
            Some(d) => {
                result = result * radix as f64 + d as f64;
                any = true;
            }
            None => break,
        }
    }
    if !any {
        return f64::NAN;
    }
    if neg { -result } else { result }
}

/// Flash's `escape`: everything but A-Z a-z 0-9 @ - _ . * + / becomes %XX
/// of its UTF-8 bytes.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"@-_.*+/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 {
            if let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        } else if b[i] == b'+' {
            // Flash's unescape keeps '+'.
        }
        out.push(b[i]);
        i += 1;
    }
    match String::from_utf8(out) {
        Ok(s) => s,
        Err(e) => e.into_bytes().iter().map(|&c| c as char).collect(),
    }
}

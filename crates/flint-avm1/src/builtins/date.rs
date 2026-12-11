//! Date. Times are ms since the epoch in UTC; local time adds the host's
//! timezone offset (`tz_offset_min`, local minus UTC, in minutes).

use crate::builtins::global;
use crate::object::Kind;
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

const MS_DAY: f64 = 86_400_000.0;

fn day(t: f64) -> f64 {
    (t / MS_DAY).floor()
}

fn days_in_year(y: f64) -> f64 {
    if (y % 4.0 != 0.0) || (y % 100.0 == 0.0 && y % 400.0 != 0.0) { 365.0 } else { 366.0 }
}

fn day_from_year(y: f64) -> f64 {
    365.0 * (y - 1970.0) + ((y - 1969.0) / 4.0).floor() - ((y - 1901.0) / 100.0).floor() + ((y - 1601.0) / 400.0).floor()
}

fn year_from_time(t: f64) -> f64 {
    let mut y = (t / (MS_DAY * 365.2425)).floor() + 1970.0;
    while day_from_year(y) * MS_DAY > t {
        y -= 1.0;
    }
    while day_from_year(y + 1.0) * MS_DAY <= t {
        y += 1.0;
    }
    y
}

const CUM: [f64; 13] = [0.0, 31.0, 59.0, 90.0, 120.0, 151.0, 181.0, 212.0, 243.0, 273.0, 304.0, 334.0, 365.0];

/// (year, month 0-11, date 1-31)
fn ymd(t: f64) -> (f64, f64, f64) {
    let y = year_from_time(t);
    let d = day(t) - day_from_year(y);
    let leap = if days_in_year(y) == 366.0 { 1.0 } else { 0.0 };
    for m in 0..12 {
        let end = CUM[m + 1] + if m >= 1 { leap } else { 0.0 };
        if d < end {
            let start = CUM[m] + if m >= 2 { leap } else { 0.0 };
            return (y, m as f64, d - start + 1.0);
        }
    }
    (y, 11.0, d - 334.0 - leap + 1.0)
}

fn make_day(y: f64, m: f64, d: f64) -> f64 {
    if !y.is_finite() || !m.is_finite() || !d.is_finite() {
        return f64::NAN;
    }
    let y = y + (m / 12.0).floor();
    let m = m.rem_euclid(12.0) as usize;
    let leap = if days_in_year(y) == 366.0 && m >= 2 { 1.0 } else { 0.0 };
    day_from_year(y) + CUM[m] + leap + d - 1.0
}

fn make_time(h: f64, mi: f64, s: f64, ms: f64) -> f64 {
    h * 3_600_000.0 + mi * 60_000.0 + s * 1000.0 + ms
}

fn time_clip(t: f64) -> f64 {
    if !t.is_finite() || t.abs() > 8.64e15 { f64::NAN } else { t.trunc() }
}

/// Broken-down time: [year, month, date, hours, minutes, seconds, ms, weekday].
fn parts(t: f64) -> [f64; 8] {
    let (y, m, d) = ymd(t);
    let ms_in_day = t.rem_euclid(MS_DAY);
    [
        y,
        m,
        d,
        (ms_in_day / 3_600_000.0).floor(),
        (ms_in_day / 60_000.0).floor() % 60.0,
        (ms_in_day / 1000.0).floor() % 60.0,
        ms_in_day % 1000.0,
        (day(t) + 4.0).rem_euclid(7.0),
    ]
}

fn from_parts(p: &[f64]) -> f64 {
    make_day(p[0], p[1], p[2]) * MS_DAY + make_time(p[3], p[4], p[5], p[6])
}

fn tz(h: &dyn Avm1Host) -> f64 {
    h.tz_offset_min() * 60_000.0
}

fn this_time(avm: &Avm1, this: &Value) -> Option<f64> {
    if let Value::Object(o) = this {
        if let Kind::Date(t) = avm.heap.get(*o).kind {
            return Some(t);
        }
    }
    None
}

fn set_time(avm: &mut Avm1, this: &Value, t: f64) -> f64 {
    let t = time_clip(t);
    if let Value::Object(o) = this {
        avm.heap.get_mut(*o).kind = Kind::Date(t);
    }
    t
}

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let t = if args.is_empty() {
        h.date_ms().floor()
    } else if args.len() == 1 {
        avm.to_number(h, &args[0])?
    } else {
        let mut p = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        for (i, a) in args.iter().take(7).enumerate() {
            p[i] = avm.to_number(h, a)?;
        }
        if (0.0..=99.0).contains(&p[0]) {
            p[0] += 1900.0;
        }
        from_parts(&p) - tz(h)
    };
    let this = match this {
        Value::Object(_) => this,
        _ => {
            let p = avm.protos.date;
            Value::Object(avm.alloc(Some(p), Kind::Date(0.0)))
        }
    };
    set_time(avm, &this, t);
    Ok(this)
}

fn call(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    let t = h.date_ms().floor();
    let p = avm.protos.date;
    let d = Value::Object(avm.alloc(Some(p), Kind::Date(t)));
    to_string(avm, h, d, &[])
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(t) = this_time(avm, &this) else {
        return Ok(Value::str("[object Object]"));
    };
    if t.is_nan() {
        return Ok(Value::str("Invalid Date"));
    }
    let off = h.tz_offset_min();
    let p = parts(t + off * 60_000.0);
    let sign = if off < 0.0 { '-' } else { '+' };
    let off = off.abs() as i64;
    Ok(Value::from(format!(
        "{} {} {} {:02}:{:02}:{:02} GMT{}{:02}{:02} {}",
        DAYS[p[7] as usize],
        MONTHS[p[1] as usize],
        p[2] as i64,
        p[3] as i64,
        p[4] as i64,
        p[5] as i64,
        sign,
        off / 60,
        off % 60,
        p[0] as i64
    )))
}

fn value_of(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(this_time(avm, &this).unwrap_or(f64::NAN)))
}

fn utc(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let mut p = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (i, a) in args.iter().take(7).enumerate() {
        p[i] = avm.to_number(h, a)?;
    }
    if (0.0..=99.0).contains(&p[0]) {
        p[0] += 1900.0;
    }
    Ok(Value::Number(time_clip(from_parts(&p))))
}

macro_rules! getter {
    ($name:ident, $idx:expr, $local:expr, $adj:expr) => {
        fn $name(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
            let Some(t) = this_time(avm, &this) else { return Ok(Value::Undefined) };
            if t.is_nan() {
                return Ok(Value::Number(f64::NAN));
            }
            let t = if $local { t + tz(h) } else { t };
            let v: f64 = parts(t)[$idx];
            let adj: fn(f64) -> f64 = $adj;
            Ok(Value::Number(adj(v)))
        }
    };
}

getter!(get_full_year, 0, true, |v| v);
getter!(get_year, 0, true, |v| v - 1900.0);
getter!(get_month, 1, true, |v| v);
getter!(get_date, 2, true, |v| v);
getter!(get_hours, 3, true, |v| v);
getter!(get_minutes, 4, true, |v| v);
getter!(get_seconds, 5, true, |v| v);
getter!(get_ms, 6, true, |v| v);
getter!(get_day, 7, true, |v| v);
getter!(get_utc_full_year, 0, false, |v| v);
getter!(get_utc_year, 0, false, |v| v - 1900.0);
getter!(get_utc_month, 1, false, |v| v);
getter!(get_utc_date, 2, false, |v| v);
getter!(get_utc_hours, 3, false, |v| v);
getter!(get_utc_minutes, 4, false, |v| v);
getter!(get_utc_seconds, 5, false, |v| v);
getter!(get_utc_ms, 6, false, |v| v);
getter!(get_utc_day, 7, false, |v| v);

fn get_time(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, a: &[Value]) -> Res<Value> {
    value_of(avm, h, this, a)
}

fn get_tz(_: &mut Avm1, h: &mut dyn Avm1Host, _: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(-h.tz_offset_min()))
}

fn set_time_fn(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, a: &[Value]) -> Res<Value> {
    let t = match a.first() {
        Some(v) => avm.to_number(h, v)?,
        None => f64::NAN,
    };
    Ok(Value::Number(set_time(avm, &this, t)))
}

/// Shared body of the setters: overwrite parts starting at `first`.
fn set_parts(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, a: &[Value], first: usize, max: usize, local: bool, year2: bool) -> Res<Value> {
    let Some(t) = this_time(avm, &this) else { return Ok(Value::Undefined) };
    let off = if local { tz(h) } else { 0.0 };
    let base = if t.is_nan() { if first == 0 { 0.0 } else { return Ok(Value::Number(f64::NAN)) } } else { t + off };
    let mut p = parts(base);
    for (i, v) in a.iter().take(max).enumerate() {
        p[first + i] = avm.to_number(h, v)?;
    }
    if a.is_empty() {
        return Ok(Value::Number(set_time(avm, &this, f64::NAN)));
    }
    if year2 && (0.0..=99.0).contains(&p[0]) {
        p[0] += 1900.0;
    }
    let t = from_parts(&p[..7]) - off;
    Ok(Value::Number(set_time(avm, &this, t)))
}

macro_rules! setter {
    ($name:ident, $first:expr, $max:expr, $local:expr, $y2:expr) => {
        fn $name(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, a: &[Value]) -> Res<Value> {
            set_parts(avm, h, this, a, $first, $max, $local, $y2)
        }
    };
}

setter!(set_full_year, 0, 3, true, false);
setter!(set_year, 0, 3, true, true);
setter!(set_month, 1, 2, true, false);
setter!(set_date, 2, 1, true, false);
setter!(set_hours, 3, 4, true, false);
setter!(set_minutes, 4, 3, true, false);
setter!(set_seconds, 5, 2, true, false);
setter!(set_ms, 6, 1, true, false);
setter!(set_utc_full_year, 0, 3, false, false);
setter!(set_utc_month, 1, 2, false, false);
setter!(set_utc_date, 2, 1, false, false);
setter!(set_utc_hours, 3, 4, false, false);
setter!(set_utc_minutes, 4, 3, false, false);
setter!(set_utc_seconds, 5, 2, false, false);
setter!(set_utc_ms, 6, 1, false, false);

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.date;
    let ctor = avm.new_class(call, Some(construct), p);
    for (n, f) in [
        ("toString", to_string as crate::NativeFn),
        ("valueOf", value_of),
        ("getTime", get_time),
        ("getTimezoneOffset", get_tz),
        ("getFullYear", get_full_year),
        ("getYear", get_year),
        ("getMonth", get_month),
        ("getDate", get_date),
        ("getDay", get_day),
        ("getHours", get_hours),
        ("getMinutes", get_minutes),
        ("getSeconds", get_seconds),
        ("getMilliseconds", get_ms),
        ("getUTCFullYear", get_utc_full_year),
        ("getUTCYear", get_utc_year),
        ("getUTCMonth", get_utc_month),
        ("getUTCDate", get_utc_date),
        ("getUTCDay", get_utc_day),
        ("getUTCHours", get_utc_hours),
        ("getUTCMinutes", get_utc_minutes),
        ("getUTCSeconds", get_utc_seconds),
        ("getUTCMilliseconds", get_utc_ms),
        ("setTime", set_time_fn),
        ("setFullYear", set_full_year),
        ("setYear", set_year),
        ("setMonth", set_month),
        ("setDate", set_date),
        ("setHours", set_hours),
        ("setMinutes", set_minutes),
        ("setSeconds", set_seconds),
        ("setMilliseconds", set_ms),
        ("setUTCFullYear", set_utc_full_year),
        ("setUTCMonth", set_utc_month),
        ("setUTCDate", set_utc_date),
        ("setUTCHours", set_utc_hours),
        ("setUTCMinutes", set_utc_minutes),
        ("setUTCSeconds", set_utc_seconds),
        ("setUTCMilliseconds", set_utc_ms),
    ] {
        avm.define_fn(p, n, f);
    }
    avm.define_fn(ctor, "UTC", utc);
    global(avm, "Date", Value::Object(ctor));
}

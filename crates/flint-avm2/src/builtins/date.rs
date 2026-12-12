//! Date. Times are milliseconds since 1970 in UTC; local time adds the
//! host's offset for that moment.

use crate::natives::Pack;
use crate::object::{ClassId, NativeData};
use crate::value::Value;
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class Date dynamic
 m toString:String valueOf:Number getTime:Number setTime:Number getTimezoneOffset:Number
 m toDateString:String toTimeString:String toLocaleString:String toLocaleDateString:String toLocaleTimeString:String toUTCString:String toJSON:*
 sm UTC:Number parse:Number
 p time:Number
 g timezoneOffset:Number
 c length:int=7
 m getFullYear:Number getMonth:Number getDate:Number getHours:Number getMinutes:Number getSeconds:Number getMilliseconds:Number getDay:Number setFullYear:Number setMonth:Number setDate:Number setHours:Number setMinutes:Number setSeconds:Number setMilliseconds:Number
 p fullYear:Number month:Number date:Number hours:Number minutes:Number seconds:Number milliseconds:Number
 g day:Number
 m getUTCFullYear:Number getUTCMonth:Number getUTCDate:Number getUTCHours:Number getUTCMinutes:Number getUTCSeconds:Number getUTCMilliseconds:Number getUTCDay:Number setUTCFullYear:Number setUTCMonth:Number setUTCDate:Number setUTCHours:Number setUTCMinutes:Number setUTCSeconds:Number setUTCMilliseconds:Number
 p fullYearUTC:Number monthUTC:Number dateUTC:Number hoursUTC:Number minutesUTC:Number secondsUTC:Number millisecondsUTC:Number
 g dayUTC:Number
",
    fns: &[
        ("Date", init),
        ("Date()", call),
        ("Date.toString", to_string),
        ("Date.toLocaleString", to_locale_string),
        ("Date.toDateString", to_date_string),
        ("Date.toLocaleDateString", to_date_string),
        ("Date.toTimeString", to_time_string),
        ("Date.toLocaleTimeString", to_locale_time_string),
        ("Date.toUTCString", to_utc_string),
        ("Date.toJSON", to_json),
        ("Date.valueOf", get_time),
        ("Date.getTime", get_time),
        ("Date.time", get_time),
        ("Date.setTime", set_time),
        ("Date.time=", set_time),
        ("Date.getTimezoneOffset", timezone),
        ("Date.timezoneOffset", timezone),
        ("Date.UTC", utc),
        ("Date.parse", parse_fn),
        ("Date.getFullYear", get_fullyear),
        ("Date.fullYear", get_fullyear),
        ("Date.getMonth", get_month),
        ("Date.month", get_month),
        ("Date.getDate", get_date),
        ("Date.date", get_date),
        ("Date.getHours", get_hours),
        ("Date.hours", get_hours),
        ("Date.getMinutes", get_minutes),
        ("Date.minutes", get_minutes),
        ("Date.getSeconds", get_seconds),
        ("Date.seconds", get_seconds),
        ("Date.getMilliseconds", get_milliseconds),
        ("Date.milliseconds", get_milliseconds),
        ("Date.getDay", get_day),
        ("Date.day", get_day),
        ("Date.setFullYear", set_fullyear),
        ("Date.fullYear=", set_fullyear),
        ("Date.setMonth", set_month),
        ("Date.month=", set_month),
        ("Date.setDate", set_date),
        ("Date.date=", set_date),
        ("Date.setHours", set_hours),
        ("Date.hours=", set_hours),
        ("Date.setMinutes", set_minutes),
        ("Date.minutes=", set_minutes),
        ("Date.setSeconds", set_seconds),
        ("Date.seconds=", set_seconds),
        ("Date.setMilliseconds", set_milliseconds),
        ("Date.milliseconds=", set_milliseconds),
        ("Date.getUTCFullYear", get_utcfullyear),
        ("Date.fullYearUTC", get_utcfullyear),
        ("Date.getUTCMonth", get_utcmonth),
        ("Date.monthUTC", get_utcmonth),
        ("Date.getUTCDate", get_utcdate),
        ("Date.dateUTC", get_utcdate),
        ("Date.getUTCHours", get_utchours),
        ("Date.hoursUTC", get_utchours),
        ("Date.getUTCMinutes", get_utcminutes),
        ("Date.minutesUTC", get_utcminutes),
        ("Date.getUTCSeconds", get_utcseconds),
        ("Date.secondsUTC", get_utcseconds),
        ("Date.getUTCMilliseconds", get_utcmilliseconds),
        ("Date.millisecondsUTC", get_utcmilliseconds),
        ("Date.getUTCDay", get_utcday),
        ("Date.dayUTC", get_utcday),
        ("Date.setUTCFullYear", set_utcfullyear),
        ("Date.fullYearUTC=", set_utcfullyear),
        ("Date.setUTCMonth", set_utcmonth),
        ("Date.monthUTC=", set_utcmonth),
        ("Date.setUTCDate", set_utcdate),
        ("Date.dateUTC=", set_utcdate),
        ("Date.setUTCHours", set_utchours),
        ("Date.hoursUTC=", set_utchours),
        ("Date.setUTCMinutes", set_utcminutes),
        ("Date.minutesUTC=", set_utcminutes),
        ("Date.setUTCSeconds", set_utcseconds),
        ("Date.secondsUTC=", set_utcseconds),
        ("Date.setUTCMilliseconds", set_utcmilliseconds),
        ("Date.millisecondsUTC=", set_utcmilliseconds),
    ],
    allocs: &[("Date", alloc)],
};

fn alloc(_: &mut Cx, _: ClassId) -> Res<NativeData> {
    Ok(NativeData::Date(f64::NAN))
}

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

fn local(cx: &mut Cx, t: f64) -> f64 {
    if t.is_finite() { t + cx.host.tz_offset(t) * 60_000.0 } else { t }
}

/// The UTC time of a local one.
fn from_local(cx: &mut Cx, t: f64) -> f64 {
    if !t.is_finite() {
        return t;
    }
    let guess = t - cx.host.tz_offset(t) * 60_000.0;
    t - cx.host.tz_offset(guess) * 60_000.0
}

pub fn time(cx: &Cx, this: &Value) -> f64 {
    match crate::props::native(cx, this) {
        Some(NativeData::Date(t)) => *t,
        _ => f64::NAN,
    }
}

fn store(cx: &mut Cx, this: &Value, t: f64) -> Value {
    let t = time_clip(t);
    if let Value::Obj(o) = this {
        cx.avm.heap.get_mut(*o).native = NativeData::Date(t);
    }
    Value::Number(t)
}

fn args7(cx: &mut Cx, a: &[Value]) -> Res<[f64; 7]> {
    let mut p = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (i, v) in a.iter().take(7).enumerate() {
        p[i] = cx.to_num(v)?;
    }
    if (0.0..=99.0).contains(&p[0]) {
        p[0] += 1900.0;
    }
    Ok(p)
}

fn init(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let t = match a {
        [] => cx.host.date_ms().floor(),
        [Value::Str(s)] => parse(cx, &s.to_utf8()),
        [v] => cx.to_num(v)?,
        a => {
            let p = args7(cx, a)?;
            from_local(cx, from_parts(&p))
        }
    };
    store(cx, this, t);
    Ok(Value::Undefined)
}

fn call(cx: &mut Cx, _: &Value, _: &[Value]) -> Res<Value> {
    let d = cx.make("Date", &[])?;
    to_string(cx, &d, &[])
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Formats: d weekday and date, t 24-hour time, z zone, a am/pm time, y
/// year.
fn format(cx: &mut Cx, this: &Value, f: &str, is_utc: bool) -> Res<Value> {
    let t = time(cx, this);
    if t.is_nan() {
        return Ok("Invalid Date".into());
    }
    let off = if is_utc { 0.0 } else { cx.host.tz_offset(t) };
    let p = parts(t + off * 60_000.0);
    let mut out: Vec<String> = Vec::new();
    for c in f.chars() {
        out.push(match c {
            'd' => format!("{} {} {}", DAYS[p[7] as usize % 7], MONTHS[p[1] as usize % 12], p[2]),
            't' => format!("{:02}:{:02}:{:02}", p[3], p[4], p[5]),
            'a' => {
                let h = p[3] as i32 % 12;
                format!("{:02}:{:02}:{:02} {}", if h == 0 { 12 } else { h }, p[4], p[5], if p[3] < 12.0 { "AM" } else { "PM" })
            }
            'z' => {
                let m = off.abs() as i64;
                format!("GMT{}{:02}{:02}", if off < 0.0 { '-' } else { '+' }, m / 60, m % 60)
            }
            'u' => "UTC".to_string(),
            _ => format!("{}", p[0]),
        });
    }
    Ok(out.join(" ").into())
}

fn to_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    format(cx, this, "dtzy", false)
}
fn to_locale_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    format(cx, this, "dya", false)
}
fn to_date_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    format(cx, this, "dy", false)
}
fn to_time_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    format(cx, this, "tz", false)
}
fn to_locale_time_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    format(cx, this, "a", false)
}
fn to_utc_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    format(cx, this, "dtyu", true)
}

fn to_json(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    to_string(cx, this, &[])
}

fn get_time(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Number(time(cx, this)))
}

fn set_time(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let t = cx.num(a, 0, f64::NAN)?;
    Ok(store(cx, this, t))
}

fn timezone(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let t = time(cx, this);
    Ok(Value::Number(-cx.host.tz_offset(t)))
}

fn utc(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let p = args7(cx, a)?;
    Ok(Value::Number(time_clip(from_parts(&p))))
}

fn parse_fn(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "")?.to_string();
    Ok(Value::Number(parse(cx, &s)))
}

/// Flash's date formats: "Sat Nov 30 1974", "1974/11/30 12:00:00 GMT-0800",
/// "11/30/1974" and the like, in any order.
fn parse(cx: &mut Cx, s: &str) -> f64 {
    let (mut y, mut m, mut d) = (None, None, None);
    let mut t = [0.0; 3];
    let mut off = None;
    for w in s.replace(',', " ").split_whitespace() {
        let u = w.to_ascii_uppercase();
        if let Some(z) = u.strip_prefix("GMT").or_else(|| u.strip_prefix("UTC")) {
            if z.is_empty() {
                off = Some(0.0);
            } else if let Ok(n) = z.parse::<i32>() {
                off = Some((n / 100 * 60 + n % 100) as f64);
            } else {
                return f64::NAN;
            }
        } else if w.contains(':') {
            for (i, x) in w.split(':').take(3).enumerate() {
                match x.parse::<f64>() {
                    Ok(v) => t[i] = v,
                    Err(_) => return f64::NAN,
                }
            }
        } else if w.contains('/') {
            let n: Vec<f64> = w.split('/').filter_map(|x| x.parse().ok()).collect();
            if n.len() != 3 {
                return f64::NAN;
            }
            if n[0] > 31.0 {
                (y, m, d) = (Some(n[0]), Some(n[1] - 1.0), Some(n[2]));
            } else {
                (m, d, y) = (Some(n[0] - 1.0), Some(n[1]), Some(n[2]));
            }
        } else if u == "AM" || u == "PM" {
            if t[0] == 12.0 {
                t[0] = 0.0;
            }
            if u == "PM" {
                t[0] += 12.0;
            }
        } else if let Ok(n) = w.parse::<f64>() {
            if d.is_none() && n <= 31.0 {
                d = Some(n);
            } else {
                y = Some(n);
            }
        } else if let Some(i) = MONTHS.iter().position(|x| u.starts_with(&x.to_ascii_uppercase())) {
            m = Some(i as f64);
        } else if !DAYS.iter().any(|x| u.starts_with(&x.to_ascii_uppercase())) {
            return f64::NAN;
        }
    }
    let (Some(y), Some(m), Some(d)) = (y, m, d) else {
        return f64::NAN;
    };
    let t = from_parts(&[y, m, d, t[0], t[1], t[2], 0.0]);
    match off {
        Some(o) => t - o * 60_000.0,
        None => from_local(cx, t),
    }
}

fn set_parts(cx: &mut Cx, this: &Value, a: &[Value], first: usize, max: usize, is_local: bool) -> Res<Value> {
    let t = time(cx, this);
    let t = if is_local { local(cx, t) } else { t };
    if a.is_empty() || (t.is_nan() && first != 0) {
        return Ok(store(cx, this, f64::NAN));
    }
    let mut p = parts(if t.is_nan() { 0.0 } else { t });
    for (i, v) in a.iter().take(max).enumerate() {
        p[first + i] = cx.to_num(v)?;
    }
    let t = from_parts(&p[..7]);
    let t = if is_local { from_local(cx, t) } else { t };
    Ok(store(cx, this, t))
}

macro_rules! fields {
    ($($n:ident $k:ident $l:ident $i:literal $($m:literal)?;)*) => {
        $(fields!(@$k $n $l $i $($m)?);)*
    };
    (@get $n:ident $l:ident $i:literal) => {
        fn $n(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
            let t = time(cx, this);
            let t = if $l { local(cx, t) } else { t };
            Ok(Value::Number(if t.is_nan() { t } else { parts(t)[$i] }))
        }
    };
    (@set $n:ident $l:ident $i:literal $m:literal) => {
        fn $n(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
            set_parts(cx, this, a, $i, $m, $l)
        }
    };
}

fields! {
    get_fullyear get true 0;
    get_month get true 1;
    get_date get true 2;
    get_hours get true 3;
    get_minutes get true 4;
    get_seconds get true 5;
    get_milliseconds get true 6;
    get_day get true 7;
    set_fullyear set true 0 3;
    set_month set true 1 2;
    set_date set true 2 1;
    set_hours set true 3 4;
    set_minutes set true 4 3;
    set_seconds set true 5 2;
    set_milliseconds set true 6 1;
    get_utcfullyear get false 0;
    get_utcmonth get false 1;
    get_utcdate get false 2;
    get_utchours get false 3;
    get_utcminutes get false 4;
    get_utcseconds get false 5;
    get_utcmilliseconds get false 6;
    get_utcday get false 7;
    set_utcfullyear set false 0 3;
    set_utcmonth set false 1 2;
    set_utcdate set false 2 1;
    set_utchours set false 3 4;
    set_utcminutes set false 4 3;
    set_utcseconds set false 5 2;
    set_utcmilliseconds set false 6 1;
}

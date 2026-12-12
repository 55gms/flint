//! RegExp, on the `regress` engine, and the String methods that take one.

use regress::{Flags, Regex};

use crate::builtins::string::this as this_str;
use crate::natives::Pack;
use crate::object::{ClassId, NativeData};
use crate::strs::AvmStr;
use crate::value::Value;
use crate::{Cx, Res};

pub struct RegExpData {
    pub source: AvmStr,
    pub re: Option<Regex>,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dotall: bool,
    pub extended: bool,
    pub last_index: usize,
}

pub const PACK: Pack = Pack {
    decls: "
class RegExp dynamic
 g source:String global:Boolean ignoreCase:Boolean multiline:Boolean dotall:Boolean extended:Boolean
 p lastIndex:int
 m exec:* test:Boolean toString:String
 c length:int=1
",
    fns: &[
        ("RegExp", init),
        ("RegExp()", call),
        ("RegExp.source", |cx, t, _| Ok(get(cx, t, |r| Value::Str(r.source.clone())))),
        ("RegExp.global", |cx, t, _| Ok(get(cx, t, |r| Value::Bool(r.global)))),
        ("RegExp.ignoreCase", |cx, t, _| Ok(get(cx, t, |r| Value::Bool(r.ignore_case)))),
        ("RegExp.multiline", |cx, t, _| Ok(get(cx, t, |r| Value::Bool(r.multiline)))),
        ("RegExp.dotall", |cx, t, _| Ok(get(cx, t, |r| Value::Bool(r.dotall)))),
        ("RegExp.extended", |cx, t, _| Ok(get(cx, t, |r| Value::Bool(r.extended)))),
        ("RegExp.lastIndex", |cx, t, _| Ok(get(cx, t, |r| Value::Int(r.last_index as i32)))),
        ("RegExp.lastIndex=", set_last_index),
        ("RegExp.exec", exec),
        ("RegExp.test", test),
        ("RegExp.toString", to_string),
    ],
    allocs: &[("RegExp", alloc)],
};

fn alloc(_: &mut Cx, _: ClassId) -> Res<NativeData> {
    Ok(NativeData::RegExp(Box::new(compile(&"".into(), ""))))
}

fn data<'a>(cx: &'a Cx, v: &Value) -> Option<&'a RegExpData> {
    match crate::props::native(cx, v) {
        Some(NativeData::RegExp(r)) => Some(r),
        _ => None,
    }
}

fn data_mut<'a>(cx: &'a mut Cx, v: &Value) -> Option<&'a mut RegExpData> {
    match &mut cx.avm.heap.get_mut(v.obj()?).native {
        NativeData::RegExp(r) => Some(r),
        _ => None,
    }
}

fn get(cx: &Cx, v: &Value, f: fn(&RegExpData) -> Value) -> Value {
    data(cx, v).map(f).unwrap_or_default()
}

fn set_last_index(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let n = cx.int(a, 0, 0)?.max(0) as usize;
    if let Some(r) = data_mut(cx, t) {
        r.last_index = n;
    }
    Ok(Value::Undefined)
}

/// Rewrites what only PCRE (and so Flash) accepts: `(?P<name>`, and the
/// `x` flag's white space and comments.
fn translate(src: &str, extended: bool) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let (mut i, mut class) = (0, false);
    while i < c.len() {
        match c[i] {
            '\\' => {
                out.push('\\');
                i += 1;
                if i < c.len() {
                    out.push(c[i]);
                }
            }
            '[' if !class => {
                class = true;
                out.push('[');
            }
            '[' => out.push_str("\\["),
            ']' if class => {
                class = false;
                out.push(']');
            }
            '(' if !class && c[i..].starts_with(&['(', '?', 'P', '<']) => {
                out.push_str("(?<");
                i += 3;
            }
            ch if extended && !class && ch.is_whitespace() => {}
            '#' if extended && !class => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            ch => out.push(ch),
        }
        i += 1;
    }
    out
}

fn compile(src: &AvmStr, flags: &str) -> RegExpData {
    let has = |c| flags.contains(c);
    let f = Flags { icase: has('i'), multiline: has('m'), dot_all: has('s'), ..Flags::default() };
    let text = translate(&src.to_utf8(), has('x'));
    RegExpData {
        source: src.clone(),
        re: Regex::with_flags(&text, f).ok(),
        global: has('g'),
        ignore_case: has('i'),
        multiline: has('m'),
        dotall: has('s'),
        extended: has('x'),
        last_index: 0,
    }
}

fn init(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let d = match a.first().and_then(|v| data(cx, v)) {
        Some(r) => {
            let f: String = [(r.global, 'g'), (r.ignore_case, 'i'), (r.multiline, 'm'), (r.dotall, 's'), (r.extended, 'x')]
                .iter()
                .filter(|x| x.0)
                .map(|x| x.1)
                .collect();
            compile(&r.source.clone(), &f)
        }
        None => {
            let s = cx.string(a, 0, "")?;
            let f = cx.opt_str(a, 1)?.map(|f| f.to_string()).unwrap_or_default();
            compile(&s, &f)
        }
    };
    if let Some(r) = data_mut(cx, t) {
        *r = d;
    }
    Ok(Value::Undefined)
}

fn call(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    if let Some(v) = a.first() {
        if data(cx, v).is_some() {
            return Ok(v.clone());
        }
    }
    cx.make("RegExp", a)
}

fn to_string(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    Ok(get(cx, t, |r| {
        let mut s = format!("/{}/", r.source);
        for (on, c) in [(r.global, 'g'), (r.ignore_case, 'i'), (r.multiline, 'm'), (r.dotall, 's'), (r.extended, 'x')] {
            if on {
                s.push(c);
            }
        }
        s.into()
    }))
}

struct Hit {
    /// The whole match, then the groups.
    groups: Vec<Option<(usize, usize)>>,
    names: Vec<(String, Option<(usize, usize)>)>,
}

fn find(re: &RegExpData, s: &[u16], from: usize) -> Option<Hit> {
    if from > s.len() {
        return None;
    }
    let m = re.re.as_ref()?.find_from_ucs2(s, from).next()?;
    let mut groups = vec![Some((m.range.start, m.range.end))];
    groups.extend(m.captures.iter().map(|c| c.as_ref().map(|r| (r.start, r.end))));
    let names = m.named_groups().map(|(n, r)| (n.to_string(), r.map(|r| (r.start, r.end)))).collect();
    Some(Hit { groups, names })
}

fn group(s: &AvmStr, g: Option<(usize, usize)>) -> Value {
    g.map(|(b, e)| Value::Str(s.slice(b, e))).unwrap_or_default()
}

fn result(cx: &mut Cx, s: &AvmStr, h: &Hit) -> Value {
    let a = cx.avm.new_array(h.groups.iter().map(|g| group(s, *g)).collect());
    if let Value::Obj(o) = &a {
        let start = h.groups[0].map_or(0, |g| g.0);
        cx.avm.set_dynamic(*o, "index", Value::Int(start as i32));
        cx.avm.set_dynamic(*o, "input", Value::Str(s.clone()));
        for (n, g) in &h.names {
            cx.avm.set_dynamic(*o, n, group(s, *g));
        }
    }
    a
}

/// One match from `lastIndex` (global) or the start, moving `lastIndex`.
fn step(cx: &mut Cx, t: &Value, s: &AvmStr) -> Option<Hit> {
    let u = s.to_units();
    let r = data_mut(cx, t)?;
    let from = if r.global { r.last_index } else { 0 };
    let h = find(r, &u, from);
    if r.global {
        r.last_index = match &h {
            Some(h) => {
                let (b, e) = h.groups[0].unwrap_or((0, 0));
                if b == e { e + 1 } else { e }
            }
            None => 0,
        };
    }
    h
}

fn exec(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "")?;
    Ok(match step(cx, t, &s) {
        Some(h) => result(cx, &s, &h),
        None => Value::Null,
    })
}

fn test(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "")?;
    Ok(Value::Bool(step(cx, t, &s).is_some()))
}

fn all(re: &RegExpData, u: &[u16], once: bool) -> Vec<Hit> {
    let mut v = Vec::new();
    let mut from = 0;
    while let Some(h) = find(re, u, from) {
        let (b, e) = h.groups[0].unwrap_or((0, 0));
        from = if e == b { e + 1 } else { e };
        v.push(h);
        if once {
            break;
        }
    }
    v
}

/// The argument as a RegExp, making one from a string.
fn regexp(cx: &mut Cx, v: Option<&Value>) -> Res<Value> {
    match v {
        Some(v) if data(cx, v).is_some() => Ok(v.clone()),
        v => {
            let s = match v {
                Some(v) => cx.to_str(v)?,
                None => "undefined".into(),
            };
            cx.make("RegExp", &[Value::Str(s)])
        }
    }
}

pub fn string_match(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this_str(cx, t)?;
    let r = regexp(cx, a.first())?;
    if data(cx, &r).is_some_and(|r| r.global) {
        let u = s.to_units();
        let l = data(cx, &r).map(|r| all(r, &u, false)).unwrap_or_default();
        let v = l.iter().map(|h| group(&s, h.groups[0])).collect();
        return Ok(cx.avm.new_array(v));
    }
    exec(cx, &r, &[Value::Str(s)])
}

pub fn string_search(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this_str(cx, t)?;
    let r = regexp(cx, a.first())?;
    let u = s.to_units();
    let i = data(cx, &r).and_then(|r| find(r, &u, 0)).and_then(|h| h.groups[0]).map_or(-1, |g| g.0 as i32);
    Ok(Value::Int(i))
}

/// Expands `$1`, `$&` and friends.
fn expand(out: &mut Vec<u16>, rep: &[u16], s: &[u16], h: &Hit) {
    let d = |c: u16| if (48..58).contains(&c) { Some((c - 48) as usize) } else { None };
    let (b, e) = h.groups[0].unwrap_or((0, 0));
    let mut i = 0;
    while i < rep.len() {
        if rep[i] == b'$' as u16 && i + 1 < rep.len() {
            let c = rep[i + 1];
            if c == b'$' as u16 {
                out.push(c);
                i += 2;
                continue;
            }
            if c == b'&' as u16 {
                out.extend_from_slice(&s[b..e]);
                i += 2;
                continue;
            }
            if c == b'`' as u16 {
                out.extend_from_slice(&s[..b]);
                i += 2;
                continue;
            }
            if c == b'\'' as u16 {
                out.extend_from_slice(&s[e..]);
                i += 2;
                continue;
            }
            if let Some(x) = d(c) {
                let (mut n, mut used) = (x, 2);
                if let Some(y) = rep.get(i + 2).and_then(|c| d(*c)) {
                    if x * 10 + y < h.groups.len() && x * 10 + y > 0 {
                        n = x * 10 + y;
                        used = 3;
                    }
                }
                if n > 0 && n < h.groups.len() {
                    if let Some((b, e)) = h.groups[n] {
                        out.extend_from_slice(&s[b..e]);
                    }
                    i += used;
                    continue;
                }
            }
        }
        out.push(rep[i]);
        i += 1;
    }
}

pub fn string_replace(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let s = this_str(cx, t)?;
    let u = s.to_units();
    let hits = match a.first().and_then(|v| data(cx, v)) {
        Some(r) => all(r, &u, !r.global),
        None => {
            let p = cx.string(a, 0, "undefined")?;
            match s.find(&p, 0) {
                Some(i) => vec![Hit { groups: vec![Some((i, i + p.len()))], names: Vec::new() }],
                None => Vec::new(),
            }
        }
    };
    if hits.is_empty() {
        return Ok(Value::Str(s));
    }
    let f = a.get(1).cloned().unwrap_or_default();
    let callable = cx.is_callable(&f);
    let rep = if callable { Vec::new() } else { cx.to_str(&f)?.to_units() };
    let mut out = Vec::with_capacity(u.len());
    let mut last = 0;
    for h in &hits {
        let (b, e) = h.groups[0].unwrap_or((0, 0));
        out.extend_from_slice(&u[last..b.max(last)]);
        if callable {
            let mut args: Vec<Value> = h.groups.iter().map(|g| group(&s, *g)).collect();
            args.push(Value::Int(b as i32));
            args.push(Value::Str(s.clone()));
            let r = cx.call_value(&f, &Value::Null, &args)?;
            out.extend(cx.to_str(&r)?.iter());
        } else {
            expand(&mut out, &rep, &u, h);
        }
        last = e;
    }
    out.extend_from_slice(&u[last..]);
    Ok(Value::Str(AvmStr::from_units(out)))
}

pub fn split(cx: &mut Cx, s: &AvmStr, r: &Value, limit: usize) -> Res<Value> {
    let u = s.to_units();
    let hits = data(cx, r).map(|r| all(r, &u, false)).unwrap_or_default();
    let mut v = Vec::new();
    let mut last = 0;
    for h in hits {
        let (b, e) = h.groups[0].unwrap_or((0, 0));
        if b == e && (b == last || b >= u.len()) {
            continue;
        }
        v.push(Value::Str(s.slice(last, b)));
        v.extend(h.groups[1..].iter().map(|g| group(s, *g)));
        last = e;
    }
    v.push(Value::Str(s.slice(last, u.len())));
    v.truncate(limit);
    Ok(cx.avm.new_array(v))
}

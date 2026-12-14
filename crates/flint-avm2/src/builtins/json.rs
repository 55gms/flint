//! JSON.

use crate::builtins::{array, object};
use crate::natives::Pack;
use crate::object::{NativeData, Prop};
use crate::strs::AvmStr;
use crate::value::{Value, number_to_string};
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class JSON final
 sm parse:Object stringify:String
",
    fns: &[("JSON.parse", parse), ("JSON.stringify", stringify)],
    allocs: &[],
};

struct P {
    s: Vec<u16>,
    i: usize,
}

impl P {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], 32 | 9 | 10 | 13) {
            self.i += 1;
        }
    }
    fn peek(&self) -> u16 {
        self.s.get(self.i).copied().unwrap_or(0)
    }
    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        if self.peek() == c as u16 {
            self.i += 1;
            return Some(());
        }
        None
    }
    fn word(&mut self, w: &str) -> Option<()> {
        for c in w.bytes() {
            if self.peek() != c as u16 {
                return None;
            }
            self.i += 1;
        }
        Some(())
    }
    fn string(&mut self) -> Option<AvmStr> {
        self.eat(b'"')?;
        let mut v = Vec::new();
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            if c == b'"' as u16 {
                return Some(AvmStr::from_units(v));
            }
            if c == b'\\' as u16 {
                let e = *self.s.get(self.i)?;
                self.i += 1;
                v.push(match e as u8 {
                    b'n' => 10,
                    b't' => 9,
                    b'r' => 13,
                    b'b' => 8,
                    b'f' => 12,
                    b'u' => {
                        let mut n = 0u16;
                        for _ in 0..4 {
                            n = n << 4 | char::from_u32(*self.s.get(self.i)? as u32)?.to_digit(16)? as u16;
                            self.i += 1;
                        }
                        n
                    }
                    _ => e,
                });
            } else {
                v.push(c);
            }
        }
    }
}

fn value(cx: &mut Cx, p: &mut P, depth: u32) -> Option<Value> {
    if depth > 200 {
        return None;
    }
    p.ws();
    Some(match p.peek() as u8 {
        b'{' => {
            p.i += 1;
            let o = cx.avm.new_object();
            cx.avm.roots.push(o);
            let r = (|| {
                if p.eat(b'}').is_some() {
                    return Some(());
                }
                loop {
                    let k = p.string()?;
                    p.eat(b':')?;
                    let v = value(cx, p, depth + 1)?;
                    let k = cx.avm.key(&k);
                    cx.avm.heap.get_mut(o).dynamic_mut().set(k, v);
                    if p.eat(b',').is_none() {
                        return p.eat(b'}');
                    }
                }
            })();
            cx.avm.roots.pop();
            r?;
            Value::Obj(o)
        }
        b'[' => {
            p.i += 1;
            let mut v = Vec::new();
            if p.eat(b']').is_none() {
                loop {
                    v.push(value(cx, p, depth + 1)?);
                    if p.eat(b',').is_none() {
                        p.eat(b']')?;
                        break;
                    }
                }
            }
            cx.avm.new_array(v)
        }
        b'"' => Value::Str(p.string()?),
        b't' => {
            p.word("true")?;
            Value::Bool(true)
        }
        b'f' => {
            p.word("false")?;
            Value::Bool(false)
        }
        b'n' => {
            p.word("null")?;
            Value::Null
        }
        _ => {
            let b = p.i;
            while matches!(p.peek(), 48..=57 | 43 | 45 | 46 | 69 | 101) {
                p.i += 1;
            }
            let s: String = p.s[b..p.i].iter().map(|c| *c as u8 as char).collect();
            let n: f64 = s.parse().ok()?;
            if n.fract() == 0.0 && n.abs() < 2e9 && !(n == 0.0 && n.is_sign_negative()) { Value::Int(n as i32) } else { Value::Number(n) }
        }
    })
}

fn parse(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let s = cx.string(a, 0, "null")?;
    let mut p = P { s: s.to_units(), i: 0 };
    let v = value(cx, &mut p, 0);
    p.ws();
    let v = match v {
        Some(v) if p.i == p.s.len() => v,
        _ => return Err(cx.error("SyntaxError", 1132, "Invalid JSON parse input.")),
    };
    match a.get(1) {
        Some(f) if cx.is_callable(f) => {
            let f = f.clone();
            revive(cx, &Value::Null, "".into(), v, &f)
        }
        _ => Ok(v),
    }
}

fn revive(cx: &mut Cx, holder: &Value, k: AvmStr, v: Value, f: &Value) -> Res<Value> {
    if let Value::Obj(o) = &v {
        if let Some(l) = array::arr(cx, &v).cloned() {
            for (i, x) in l.into_iter().enumerate() {
                let r = revive(cx, &v, i.to_string().into(), x, f)?;
                if let Some(s) = array::arr_mut(cx, *o).and_then(|a| a.get_mut(i)) {
                    *s = r;
                }
            }
        } else {
            for (n, x) in object::keys(cx, *o) {
                let r = revive(cx, &v, n.clone(), x, f)?;
                let key = cx.avm.key(&n);
                let d = cx.avm.heap.get_mut(*o).dynamic_mut();
                if matches!(r, Value::Undefined) {
                    d.remove(key);
                } else {
                    d.set(key, r);
                }
            }
        }
    }
    cx.call_value(f, holder, &[Value::Str(k), v])
}

pub fn quote(s: &AvmStr) -> String {
    let mut o = String::from("\"");
    for c in s.to_utf8().chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\u{8}' => o.push_str("\\b"),
            '\u{c}' => o.push_str("\\f"),
            c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

struct W {
    out: String,
    indent: String,
    f: Option<Value>,
    only: Option<Vec<AvmStr>>,
    stack: Vec<flint_heap::ObjRef>,
}

fn write(cx: &mut Cx, w: &mut W, holder: &Value, k: &AvmStr, v: Value) -> Res<bool> {
    let mut v = v;
    if let Value::Obj(_) = &v {
        let key = cx.avm.atoms.to_json;
        let pn = crate::props::Pn::public(crate::props::PKey::Atom(key));
        let c = cx.avm.class_of(&v);
        let has = cx.find_trait(c, &pn).is_some() || {
            let p = v.obj().and_then(|o| cx.avm.heap.get(o).proto);
            cx.proto_get(p, &pn).is_some()
        };
        if has {
            v = cx.call_pn(&v, &pn, &[Value::Str(k.clone())])?;
        }
    }
    if let Some(f) = w.f.clone() {
        v = cx.call_value(&f, holder, &[Value::Str(k.clone()), v])?;
    }
    let o = match &v {
        Value::Undefined => return Ok(false),
        Value::Null => {
            w.out.push_str("null");
            return Ok(true);
        }
        Value::Str(s) => {
            w.out.push_str(&quote(s));
            return Ok(true);
        }
        Value::Obj(o) => *o,
        v => {
            let n = v.num();
            match n {
                Some(n) if !n.is_finite() => w.out.push_str("null"),
                Some(n) => w.out.push_str(&number_to_string(n)),
                None => w.out.push_str(if v.truthy() { "true" } else { "false" }),
            }
            return Ok(true);
        }
    };
    if matches!(cx.avm.heap.get(o).native, NativeData::Func(_)) {
        return Ok(false);
    }
    if w.stack.contains(&o) || w.stack.len() > 200 {
        return Err(cx.type_error(1129, "Cyclic structure cannot be converted to JSON string."));
    }
    w.stack.push(o);
    let nl = |w: &mut W, d: usize| {
        if !w.indent.is_empty() {
            w.out.push('\n');
            for _ in 0..d {
                let i = w.indent.clone();
                w.out.push_str(&i);
            }
        }
    };
    let d = w.stack.len();
    let is_list = !matches!(cx.avm.heap.get(o).native, NativeData::None | NativeData::Dict)
        && (array::arr(cx, &v).is_some() || cx.avm.class(cx.avm.class_of(&v)).elem.is_some());
    if is_list {
        w.out.push('[');
        for (i, x) in array::items(cx, &v).into_iter().enumerate() {
            if i > 0 {
                w.out.push(',');
            }
            nl(w, d);
            if !write(cx, w, &v, &i.to_string().into(), x)? {
                w.out.push_str("null");
            }
        }
        nl(w, d - 1);
        w.out.push(']');
    } else {
        let mut l: Vec<(AvmStr, Value)> = Vec::new();
        for n in public_props(cx, &v) {
            let x = cx.get_public(&v, &n.to_utf8())?;
            l.push((n, x));
        }
        l.extend(object::keys(cx, o));
        w.out.push('{');
        let mut any = false;
        for (n, x) in l {
            if w.only.as_ref().is_some_and(|l| !l.contains(&n)) {
                continue;
            }
            let at = w.out.len();
            if any {
                w.out.push(',');
            }
            nl(w, d);
            w.out.push_str(&quote(&n));
            w.out.push(':');
            if !w.indent.is_empty() {
                w.out.push(' ');
            }
            if write(cx, w, &v, &n, x)? {
                any = true;
            } else {
                w.out.truncate(at);
            }
        }
        if any {
            nl(w, d - 1);
        }
        w.out.push('}');
    }
    w.stack.pop();
    Ok(true)
}

/// The public variables and readable accessors of an object's class.
pub fn public_props(cx: &Cx, v: &Value) -> Vec<AvmStr> {
    let d = cx.avm.class(cx.avm.class_of(v));
    if d.abc.is_none() {
        return Vec::new();
    }
    let mut l: Vec<(u32, AvmStr)> = Vec::new();
    for (n, p) in d.props.iter() {
        match p.find(&[crate::names::PUBLIC]) {
            Some(Prop::Slot(s)) => l.push((s, cx.avm.names.str(*n).clone())),
            Some(Prop::Accessor { get: Some(g), .. }) => l.push((1 << 20 | g, cx.avm.names.str(*n).clone())),
            _ => {}
        }
    }
    l.sort_by_key(|e| e.0);
    l.into_iter().map(|e| e.1).collect()
}

fn stringify(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let v = a.first().cloned().unwrap_or_default();
    let mut w = W { out: String::new(), indent: String::new(), f: None, only: None, stack: Vec::new() };
    if let Some(r) = a.get(1) {
        if cx.is_callable(r) {
            w.f = Some(r.clone());
        } else if let Some(l) = array::arr(cx, r).cloned() {
            let mut names = Vec::new();
            for x in l {
                names.push(cx.to_str(&x)?);
            }
            w.only = Some(names);
        }
    }
    match a.get(2) {
        Some(n) if n.is_numeric() => w.indent = " ".repeat(n.prim_number().clamp(0.0, 10.0) as usize),
        Some(Value::Str(s)) => w.indent = s.to_utf8().chars().take(10).collect(),
        _ => {}
    }
    let some = write(cx, &mut w, &Value::Null, &"".into(), v)?;
    Ok(if some { w.out.into() } else { Value::Undefined })
}

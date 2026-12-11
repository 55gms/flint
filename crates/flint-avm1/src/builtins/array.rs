//! Array.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::builtins::{arg, global};
use crate::object::{DONT_DELETE, DONT_ENUM, Kind, READ_ONLY};
use crate::value::{Value, to_i32};
use crate::{Avm1, Avm1Host, Res};

pub const CASEINSENSITIVE: i32 = 1;
pub const DESCENDING: i32 = 2;
pub const UNIQUESORT: i32 = 4;
pub const RETURNINDEXEDARRAY: i32 = 8;
pub const NUMERIC: i32 = 16;

fn items(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value) -> Res<Vec<Value>> {
    if let Some(v) = avm.array_items(this) {
        return Ok(v);
    }
    // Generic: length plus numbered properties.
    let Value::Object(o) = this else {
        return Ok(Vec::new());
    };
    let n = avm.get_str(h, *o, "length")?;
    let n = avm.to_i32(h, &n)?.clamp(0, 1 << 20) as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(avm.get_str(h, *o, &i.to_string())?);
    }
    Ok(out)
}

fn store(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value, v: Vec<Value>) -> Res<()> {
    let Value::Object(o) = this else {
        return Ok(());
    };
    if let Kind::Array(a) = &mut avm.heap.get_mut(*o).kind {
        *a = v;
        return Ok(());
    }
    let n = v.len();
    for (i, x) in v.into_iter().enumerate() {
        avm.set_str(h, *o, &i.to_string(), x)?;
    }
    avm.set_str(h, *o, "length", Value::Number(n as f64))
}

fn with_array<R>(avm: &mut Avm1, this: &Value, f: impl FnOnce(&mut Vec<Value>) -> R) -> Option<R> {
    if let Value::Object(o) = this {
        if let Kind::Array(a) = &mut avm.heap.get_mut(*o).kind {
            return Some(f(a));
        }
    }
    None
}

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let v = if args.len() == 1 {
        if let Value::Number(n) = args[0] {
            let n = to_i32(n).max(0) as usize;
            vec![Value::Undefined; n.min(1 << 24)]
        } else {
            args.to_vec()
        }
    } else {
        args.to_vec()
    };
    let _ = h;
    match this {
        Value::Object(o) if !matches!(avm.heap.get(o).kind, Kind::Function(_)) => {
            avm.heap.get_mut(o).kind = Kind::Array(v);
            Ok(Value::Object(o))
        }
        _ => Ok(Value::Object(avm.new_array(v))),
    }
}

fn call(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    construct(avm, h, Value::Undefined, args)
}

fn push(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    if let Some(n) = with_array(avm, &this, |a| {
        a.extend_from_slice(args);
        a.len()
    }) {
        return Ok(Value::Number(n as f64));
    }
    let mut v = items(avm, h, &this)?;
    v.extend_from_slice(args);
    let n = v.len();
    store(avm, h, &this, v)?;
    Ok(Value::Number(n as f64))
}

fn pop(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    if let Some(r) = with_array(avm, &this, |a| a.pop().unwrap_or_default()) {
        return Ok(r);
    }
    let mut v = items(avm, h, &this)?;
    let r = v.pop().unwrap_or_default();
    store(avm, h, &this, v)?;
    Ok(r)
}

fn shift(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    if let Some(r) = with_array(avm, &this, |a| if a.is_empty() { Value::Undefined } else { a.remove(0) }) {
        return Ok(r);
    }
    let mut v = items(avm, h, &this)?;
    let r = if v.is_empty() { Value::Undefined } else { v.remove(0) };
    store(avm, h, &this, v)?;
    Ok(r)
}

fn unshift(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let mut v = items(avm, h, &this)?;
    let mut nv = args.to_vec();
    nv.append(&mut v);
    let n = nv.len();
    store(avm, h, &this, nv)?;
    Ok(Value::Number(n as f64))
}

fn join_impl(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value, sep: &str) -> Res<String> {
    let v = items(avm, h, this)?;
    let mut out = String::new();
    for (i, x) in v.iter().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        match x {
            Value::Undefined | Value::Null => {}
            _ => out.push_str(&avm.to_string(h, x)?),
        }
    }
    Ok(out)
}

fn join(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let sep = match args.first() {
        Some(Value::Undefined) | None => Rc::from(","),
        Some(v) => avm.to_string(h, v)?,
    };
    Ok(Value::from(join_impl(avm, h, &this, &sep)?))
}

fn to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(Value::from(join_impl(avm, h, &this, ",")?))
}

fn reverse(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let mut v = items(avm, h, &this)?;
    v.reverse();
    store(avm, h, &this, v)?;
    Ok(this)
}

fn rel_index(avm: &mut Avm1, h: &mut dyn Avm1Host, v: Option<&Value>, len: usize, default: usize) -> Res<usize> {
    match v {
        None | Some(Value::Undefined) => Ok(default),
        Some(v) => {
            let i = avm.to_i32(h, v)? as i64;
            Ok(if i < 0 { (len as i64 + i).max(0) as usize } else { (i as usize).min(len) })
        }
    }
}

fn slice(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let v = items(avm, h, &this)?;
    let s = rel_index(avm, h, args.first(), v.len(), 0)?;
    let e = rel_index(avm, h, args.get(1), v.len(), v.len())?;
    let out = if s < e { v[s..e].to_vec() } else { Vec::new() };
    Ok(Value::Object(avm.new_array(out)))
}

fn splice(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    if args.is_empty() {
        return Ok(Value::Undefined);
    }
    let mut v = items(avm, h, &this)?;
    let s = rel_index(avm, h, args.first(), v.len(), 0)?;
    let count = match args.get(1) {
        None => v.len() - s,
        Some(c) => (avm.to_i32(h, c)?.max(0) as usize).min(v.len() - s),
    };
    let removed: Vec<Value> = v.splice(s..s + count, args.iter().skip(2).cloned()).collect();
    store(avm, h, &this, v)?;
    Ok(Value::Object(avm.new_array(removed)))
}

fn concat(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let mut v = items(avm, h, &this)?;
    for a in args {
        match avm.array_items(a) {
            Some(mut x) => v.append(&mut x),
            None => v.push(a.clone()),
        }
    }
    Ok(Value::Object(avm.new_array(v)))
}

/// Compares two values by the sort flags (no compare function).
fn cmp_flags(avm: &mut Avm1, h: &mut dyn Avm1Host, a: &Value, b: &Value, flags: i32) -> Res<Ordering> {
    let o = if flags & NUMERIC != 0 {
        let x = avm.to_number(h, a)?;
        let y = avm.to_number(h, b)?;
        x.partial_cmp(&y).unwrap_or(Ordering::Equal)
    } else {
        // undefined sorts last.
        match (a, b) {
            (Value::Undefined, Value::Undefined) => Ordering::Equal,
            (Value::Undefined, _) => Ordering::Greater,
            (_, Value::Undefined) => Ordering::Less,
            _ => {
                let x = avm.to_string(h, a)?;
                let y = avm.to_string(h, b)?;
                if flags & CASEINSENSITIVE != 0 {
                    x.to_lowercase().encode_utf16().cmp(y.to_lowercase().encode_utf16())
                } else {
                    x.encode_utf16().cmp(y.encode_utf16())
                }
            }
        }
    };
    Ok(if flags & DESCENDING != 0 { o.reverse() } else { o })
}

/// A merge sort whose comparisons may fail (scripts can throw).
fn sort_by(n: usize, mut cmp: impl FnMut(usize, usize) -> Res<Ordering>) -> Res<Vec<usize>> {
    let mut idx: Vec<usize> = (0..n).collect();
    let mut buf = idx.clone();
    let mut width = 1;
    while width < n {
        let mut i = 0;
        while i < n {
            let mid = (i + width).min(n);
            let end = (i + 2 * width).min(n);
            let (mut l, mut r, mut k) = (i, mid, i);
            while l < mid && r < end {
                if cmp(idx[r], idx[l])? == Ordering::Less {
                    buf[k] = idx[r];
                    r += 1;
                } else {
                    buf[k] = idx[l];
                    l += 1;
                }
                k += 1;
            }
            while l < mid {
                buf[k] = idx[l];
                l += 1;
                k += 1;
            }
            while r < end {
                buf[k] = idx[r];
                r += 1;
                k += 1;
            }
            i += 2 * width;
        }
        std::mem::swap(&mut idx, &mut buf);
        width *= 2;
    }
    Ok(idx)
}

fn finish_sort(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value, v: Vec<Value>, order: Vec<usize>, flags: i32, has_dup: bool) -> Res<Value> {
    if flags & UNIQUESORT != 0 && has_dup {
        return Ok(Value::Number(0.0));
    }
    if flags & RETURNINDEXEDARRAY != 0 {
        let idx = order.iter().map(|i| Value::Number(*i as f64)).collect();
        return Ok(Value::Object(avm.new_array(idx)));
    }
    let sorted = order.iter().map(|i| v[*i].clone()).collect();
    store(avm, h, this, sorted)?;
    Ok(this.clone())
}

fn sort(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let v = items(avm, h, &this)?;
    let (f, flags) = match (args.first(), args.get(1)) {
        (Some(f), fl) if avm.is_function(f) => (Some(f.clone()), match fl {
            Some(x) => avm.to_i32(h, x)?,
            None => 0,
        }),
        (Some(x), _) if !x.is_nullish() => (None, avm.to_i32(h, x)?),
        _ => (None, 0),
    };
    let mut dup = false;
    let order = sort_by(v.len(), |a, b| {
        let o = match &f {
            Some(f) => {
                let r = avm.call(h, f.clone(), Value::Undefined, &[v[a].clone(), v[b].clone()])?;
                let n = avm.to_number(h, &r)?;
                let o = if n < 0.0 {
                    Ordering::Less
                } else if n > 0.0 {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                };
                if flags & DESCENDING != 0 { o.reverse() } else { o }
            }
            None => cmp_flags(avm, h, &v[a], &v[b], flags)?,
        };
        if o == Ordering::Equal {
            dup = true;
        }
        Ok(o)
    })?;
    finish_sort(avm, h, &this, v, order, flags, dup)
}

fn sort_on(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let v = items(avm, h, &this)?;
    let fields: Vec<Value> = match args.first() {
        Some(x) => avm.array_items(x).unwrap_or_else(|| vec![x.clone()]),
        None => return Ok(Value::Undefined),
    };
    let mut names = Vec::new();
    for f in &fields {
        let s = avm.to_string(h, f)?;
        names.push(avm.intern(&s));
    }
    let flag_list: Vec<i32> = match args.get(1) {
        Some(x) => match avm.array_items(x) {
            Some(list) => {
                let mut out = Vec::new();
                for i in list {
                    out.push(avm.to_i32(h, &i)?);
                }
                out
            }
            None => vec![avm.to_i32(h, x)?; names.len()],
        },
        None => vec![0; names.len()],
    };
    // Pre-read the fields.
    let mut keys: Vec<Vec<Value>> = Vec::with_capacity(v.len());
    for x in &v {
        let mut row = Vec::new();
        for n in &names {
            row.push(avm.get_member(h, x, *n)?);
        }
        keys.push(row);
    }
    let flags0 = flag_list.first().copied().unwrap_or(0);
    let mut dup = false;
    let order = sort_by(v.len(), |a, b| {
        for (k, fl) in names.iter().enumerate().map(|(k, _)| (k, flag_list.get(k).copied().unwrap_or(flags0))) {
            let o = cmp_flags(avm, h, &keys[a][k], &keys[b][k], fl)?;
            if o != Ordering::Equal {
                return Ok(o);
            }
        }
        dup = true;
        Ok(Ordering::Equal)
    })?;
    finish_sort(avm, h, &this, v, order, flags0, dup)
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.array;
    let ctor = avm.new_class(call, Some(construct), p);
    for (n, f) in [
        ("push", push as crate::NativeFn),
        ("pop", pop),
        ("shift", shift),
        ("unshift", unshift),
        ("join", join),
        ("toString", to_string),
        ("reverse", reverse),
        ("slice", slice),
        ("splice", splice),
        ("concat", concat),
        ("sort", sort),
        ("sortOn", sort_on),
    ] {
        avm.define_fn(p, n, f);
    }
    let fl = DONT_ENUM | DONT_DELETE | READ_ONLY;
    for (n, v) in [
        ("CASEINSENSITIVE", CASEINSENSITIVE),
        ("DESCENDING", DESCENDING),
        ("UNIQUESORT", UNIQUESORT),
        ("RETURNINDEXEDARRAY", RETURNINDEXEDARRAY),
        ("NUMERIC", NUMERIC),
    ] {
        avm.define(ctor, n, Value::Number(v as f64), fl);
    }
    global(avm, "Array", Value::Object(ctor));
    let _ = arg;
}

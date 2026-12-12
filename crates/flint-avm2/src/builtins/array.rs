//! Array.

use std::cmp::Ordering;

use flint_heap::ObjRef;

use crate::natives::Pack;
use crate::object::{ClassId, NativeData};
use crate::strs::AvmStr;
use crate::value::{Value, to_u32};
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class Array dynamic
 c CASEINSENSITIVE:uint=1 DESCENDING:uint=2 UNIQUESORT:uint=4 RETURNINDEXEDARRAY:uint=8 NUMERIC:uint=16 length:int=1
 p length:uint
 m concat:Array every:Boolean filter:Array forEach:void indexOf:int join:String lastIndexOf:int map:Array pop:*
 m push:uint reverse:Array shift:* slice:Array some:Boolean sort:* sortOn:* splice:* unshift:uint toString:String
 m toLocaleString:String insertAt:void removeAt:*
",
    fns: &[
        ("Array", init),
        ("Array()", call),
        ("Array.length", length),
        ("Array.length=", set_length),
        ("Array.concat", concat),
        ("Array.every", every),
        ("Array.filter", filter),
        ("Array.forEach", for_each),
        ("Array.indexOf", index_of),
        ("Array.lastIndexOf", last_index_of),
        ("Array.join", join),
        ("Array.map", map),
        ("Array.pop", pop),
        ("Array.push", push),
        ("Array.reverse", reverse),
        ("Array.shift", shift),
        ("Array.slice", slice),
        ("Array.some", some),
        ("Array.sort", sort),
        ("Array.sortOn", sort_on),
        ("Array.splice", splice),
        ("Array.unshift", unshift),
        ("Array.toString", to_string),
        ("Array.toLocaleString", to_string),
        ("Array.insertAt", insert_at),
        ("Array.removeAt", remove_at),
    ],
    allocs: &[("Array", alloc)],
};

fn alloc(_: &mut Cx, _: ClassId) -> Res<NativeData> {
    Ok(NativeData::Array(Vec::new()))
}

fn fill(cx: &mut Cx, a: &[Value]) -> Res<Vec<Value>> {
    Ok(match a {
        [n] if n.is_numeric() => {
            let n = n.prim_number();
            if n < 0.0 || n.fract() != 0.0 || n > 4294967295.0 {
                return Err(cx.range_error(1005, &format!("Array index is not a positive integer ({n}).")));
            }
            vec![Value::Undefined; (n as usize).min(1 << 24)]
        }
        a => a.to_vec(),
    })
}

fn init(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let v = fill(cx, a)?;
    if let Some(l) = this.obj().and_then(|o| arr_mut(cx, o)) {
        *l = v;
    }
    Ok(Value::Undefined)
}

fn call(cx: &mut Cx, _: &Value, a: &[Value]) -> Res<Value> {
    let v = fill(cx, a)?;
    Ok(cx.avm.new_array(v))
}

pub fn arr<'a>(cx: &'a Cx, o: &Value) -> Option<&'a Vec<Value>> {
    match crate::props::native(cx, o) {
        Some(NativeData::Array(v)) => Some(v),
        _ => None,
    }
}

pub fn arr_mut<'a>(cx: &'a mut Cx, o: ObjRef) -> Option<&'a mut Vec<Value>> {
    match &mut cx.avm.heap.get_mut(o).native {
        NativeData::Array(v) => Some(v),
        _ => None,
    }
}

/// The elements of an Array or any Vector.
pub fn items(cx: &Cx, o: &Value) -> Vec<Value> {
    match crate::props::native(cx, o) {
        Some(NativeData::Array(v)) => v.clone(),
        Some(NativeData::VecObj(v)) => v.v.clone(),
        Some(NativeData::VecInt(v)) => v.v.iter().map(|x| Value::Int(*x)).collect(),
        Some(NativeData::VecUint(v)) => v.v.iter().map(|x| Value::Uint(*x)).collect(),
        Some(NativeData::VecNumber(v)) => v.v.iter().map(|x| Value::Number(*x)).collect(),
        _ => Vec::new(),
    }
}

fn length(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    Ok(Value::Int(arr(cx, this).map_or(0, |v| v.len()) as i32))
}

fn set_length(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let n = to_u32(cx.num(a, 0, 0.0)?) as usize;
    if let Some(v) = this.obj().and_then(|o| arr_mut(cx, o)) {
        v.resize(n.min(1 << 24), Value::Undefined);
    }
    Ok(Value::Undefined)
}

fn concat(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut v = items(cx, this);
    for x in a {
        match arr(cx, x) {
            Some(l) => v.extend(l.iter().cloned()),
            None => v.push(x.clone()),
        }
    }
    Ok(cx.avm.new_array(v))
}

/// Calls `f(item, index, array)` for each element until it says stop.
pub fn each(
    cx: &mut Cx,
    this: &Value,
    a: &[Value],
    mut f: impl FnMut(&mut Cx, &Value, Value) -> Res<bool>,
) -> Res<()> {
    let cb = a.first().cloned().unwrap_or(Value::Null);
    let t = a.get(1).cloned().unwrap_or(Value::Null);
    if cb.is_nullish() {
        return Ok(());
    }
    let mut i = 0;
    loop {
        let x = match crate::props::native(cx, this) {
            Some(NativeData::Array(v)) => v.get(i).cloned(),
            Some(NativeData::VecObj(v)) => v.v.get(i).cloned(),
            Some(NativeData::VecInt(v)) => v.v.get(i).map(|x| Value::Int(*x)),
            Some(NativeData::VecUint(v)) => v.v.get(i).map(|x| Value::Uint(*x)),
            Some(NativeData::VecNumber(v)) => v.v.get(i).map(|x| Value::Number(*x)),
            _ => None,
        };
        let Some(x) = x else {
            return Ok(());
        };
        let r = cx.call_value(&cb, &t, &[x.clone(), Value::Int(i as i32), this.clone()])?;
        if !f(cx, &x, r)? {
            return Ok(());
        }
        i += 1;
    }
}

pub fn every(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut ok = true;
    each(cx, this, a, |_, _, r| {
        ok = r.truthy();
        Ok(ok)
    })?;
    Ok(Value::Bool(ok))
}

pub fn some(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut any = false;
    each(cx, this, a, |_, _, r| {
        any = r.truthy();
        Ok(!any)
    })?;
    Ok(Value::Bool(any))
}

pub fn for_each(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    each(cx, this, a, |_, _, _| Ok(true))?;
    Ok(Value::Undefined)
}

fn filter(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut v = Vec::new();
    each(cx, this, a, |_, x, r| {
        if r.truthy() {
            v.push(x.clone());
        }
        Ok(true)
    })?;
    Ok(cx.avm.new_array(v))
}

fn map(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut v = Vec::new();
    each(cx, this, a, |_, _, r| {
        v.push(r);
        Ok(true)
    })?;
    Ok(cx.avm.new_array(v))
}

/// Resolves a position that may count from the end.
pub fn at(n: f64, len: usize) -> usize {
    if n.is_nan() {
        0
    } else if n < 0.0 {
        (len as f64 + n.ceil()).max(0.0) as usize
    } else {
        n.min(len as f64) as usize
    }
}

pub fn index_of(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let x = a.first().cloned().unwrap_or_default();
    let v = items(cx, this);
    let from = at(cx.num(a, 1, 0.0)?, v.len());
    for (i, y) in v.iter().enumerate().skip(from) {
        if cx.strict_eq(&x, y) {
            return Ok(Value::Int(i as i32));
        }
    }
    Ok(Value::Int(-1))
}

pub fn last_index_of(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let x = a.first().cloned().unwrap_or_default();
    let v = items(cx, this);
    let from = cx.num(a, 1, f64::INFINITY)?;
    let from = if from < 0.0 { v.len() as f64 + from } else { from };
    for (i, y) in v.iter().enumerate().rev() {
        if i as f64 <= from && cx.strict_eq(&x, y) {
            return Ok(Value::Int(i as i32));
        }
    }
    Ok(Value::Int(-1))
}

pub fn join_values(cx: &mut Cx, v: &[Value], sep: &AvmStr) -> Res<Value> {
    let mut out: Vec<u16> = Vec::new();
    for (i, x) in v.iter().enumerate() {
        if i > 0 {
            out.extend(sep.iter());
        }
        if !x.is_nullish() {
            out.extend(cx.to_str(x)?.iter());
        }
    }
    Ok(Value::Str(AvmStr::from_units(out)))
}

pub fn join(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let sep = match a.first() {
        None | Some(Value::Undefined) => ",".into(),
        Some(v) => cx.to_str(v)?,
    };
    let v = items(cx, this);
    join_values(cx, &v, &sep)
}

pub fn to_string(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let v = items(cx, this);
    join_values(cx, &v, &",".into())
}

fn pop(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    Ok(arr_mut(cx, o).and_then(|v| v.pop()).unwrap_or_default())
}

fn push(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    Ok(match arr_mut(cx, o) {
        Some(v) => {
            v.extend_from_slice(a);
            Value::Uint(v.len() as u32)
        }
        None => Value::Uint(0),
    })
}

fn reverse(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    if let Some(v) = arr_mut(cx, o) {
        v.reverse();
    }
    Ok(this.clone())
}

fn shift(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    Ok(match arr_mut(cx, o) {
        Some(v) if !v.is_empty() => v.remove(0),
        _ => Value::Undefined,
    })
}

fn unshift(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    Ok(match arr_mut(cx, o) {
        Some(v) => {
            v.splice(0..0, a.iter().cloned());
            Value::Uint(v.len() as u32)
        }
        None => Value::Uint(0),
    })
}

fn slice(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let v = items(cx, this);
    let b = at(cx.num(a, 0, 0.0)?, v.len());
    let e = at(cx.num(a, 1, 16777215.0)?, v.len());
    let r = if b < e { v[b..e].to_vec() } else { Vec::new() };
    Ok(cx.avm.new_array(r))
}

fn splice(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    if a.is_empty() {
        return Ok(Value::Undefined);
    }
    let o = cx.this_obj(this)?;
    let n = arr(cx, this).map_or(0, |v| v.len());
    let b = at(cx.num(a, 0, 0.0)?, n);
    let c = cx.num(a, 1, f64::INFINITY)?;
    let c = if c.is_nan() { 0 } else { c.clamp(0.0, (n - b) as f64) as usize };
    let new = a.get(2..).unwrap_or(&[]).to_vec();
    let gone: Vec<Value> = match arr_mut(cx, o) {
        Some(v) => v.splice(b..b + c, new).collect(),
        None => Vec::new(),
    };
    Ok(cx.avm.new_array(gone))
}

fn insert_at(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    let n = arr(cx, this).map_or(0, |v| v.len());
    let i = at(cx.num(a, 0, 0.0)?, n);
    let x = a.get(1).cloned().unwrap_or_default();
    if let Some(v) = arr_mut(cx, o) {
        v.insert(i, x);
    }
    Ok(Value::Undefined)
}

fn remove_at(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    let n = arr(cx, this).map_or(0, |v| v.len());
    let i = at(cx.num(a, 0, 0.0)?, n);
    Ok(match arr_mut(cx, o) {
        Some(v) if i < v.len() => v.remove(i),
        _ => Value::Undefined,
    })
}

// Sorting. The comparison can call scripts (and be inconsistent), so this
// is a plain merge sort that stops at the first error.

pub fn merge_sort<T: Clone>(v: &mut Vec<T>, f: &mut dyn FnMut(&T, &T) -> Res<Ordering>) -> Res<()> {
    let n = v.len();
    let mut w = 1;
    while w < n {
        let mut out = Vec::with_capacity(n);
        let mut i = 0;
        while i < n {
            let (m, e) = ((i + w).min(n), (i + 2 * w).min(n));
            let (mut a, mut b) = (i, m);
            while a < m && b < e {
                if f(&v[b], &v[a])? == Ordering::Less {
                    out.push(v[b].clone());
                    b += 1;
                } else {
                    out.push(v[a].clone());
                    a += 1;
                }
            }
            out.extend_from_slice(&v[a..m]);
            out.extend_from_slice(&v[b..e]);
            i = e;
        }
        *v = out;
        w *= 2;
    }
    Ok(())
}

const CASE: u32 = 1;
const DESC: u32 = 2;
const UNIQUE: u32 = 4;
const INDEXED: u32 = 8;
const NUMERIC: u32 = 16;

/// Orders two values under sort options.
fn order(cx: &mut Cx, a: &Value, b: &Value, opt: u32) -> Res<Ordering> {
    match (matches!(a, Value::Undefined), matches!(b, Value::Undefined)) {
        (true, true) => return Ok(Ordering::Equal),
        (true, false) => return Ok(Ordering::Greater),
        (false, true) => return Ok(Ordering::Less),
        _ => {}
    }
    let o = if opt & NUMERIC != 0 {
        let (x, y) = (cx.to_num(a)?, cx.to_num(b)?);
        x.partial_cmp(&y).unwrap_or(match (x.is_nan(), y.is_nan()) {
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            _ => Ordering::Equal,
        })
    } else {
        let (x, y) = (cx.to_str(a)?, cx.to_str(b)?);
        if opt & CASE != 0 { x.to_lower().cmp_units(&y.to_lower()) } else { x.cmp_units(&y) }
    };
    Ok(if opt & DESC != 0 { o.reverse() } else { o })
}

/// Sorts by user function or options; `None` when UNIQUESORT found equals.
pub fn sort_values(cx: &mut Cx, v: Vec<Value>, f: Option<&Value>, opt: u32) -> Res<Option<Vec<(usize, Value)>>> {
    let mut v: Vec<(usize, Value)> = v.into_iter().enumerate().collect();
    let mut same = false;
    merge_sort(&mut v, &mut |a, b| {
        let o = match f {
            Some(f) => {
                let r = cx.call_value(f, &Value::Null, &[a.1.clone(), b.1.clone()])?;
                let r = cx.to_num(&r)?;
                let o = r.partial_cmp(&0.0).unwrap_or(Ordering::Equal);
                if opt & DESC != 0 { o.reverse() } else { o }
            }
            None => order(cx, &a.1, &b.1, opt)?,
        };
        same |= o == Ordering::Equal;
        Ok(o)
    })?;
    Ok(if opt & UNIQUE != 0 && same { None } else { Some(v) })
}

fn finish(cx: &mut Cx, this: &Value, v: Option<Vec<(usize, Value)>>, opt: u32) -> Res<Value> {
    let Some(v) = v else {
        return Ok(Value::Int(0));
    };
    if opt & INDEXED != 0 {
        let l = v.into_iter().map(|x| Value::Int(x.0 as i32)).collect();
        return Ok(cx.avm.new_array(l));
    }
    let o = cx.this_obj(this)?;
    if let Some(l) = arr_mut(cx, o) {
        *l = v.into_iter().map(|x| x.1).collect();
    }
    Ok(this.clone())
}

fn sort(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let (f, opt) = match a.first() {
        Some(f) if cx.is_callable(f) => (Some(f.clone()), cx.uint(a, 1, 0)?),
        Some(v) if !v.is_nullish() => (None, crate::value::to_u32(cx.to_num(v)?)),
        _ => (None, 0),
    };
    let v = items(cx, this);
    let r = sort_values(cx, v, f.as_ref(), opt)?;
    finish(cx, this, r, opt)
}

fn sort_on(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut names = Vec::new();
    match a.first() {
        Some(v) => match arr(cx, v).cloned() {
            Some(l) => {
                for x in l {
                    names.push(cx.to_str(&x)?);
                }
            }
            None => names.push(cx.to_str(v)?),
        },
        None => return Ok(Value::Undefined),
    }
    let mut opts = vec![0u32; names.len()];
    if let Some(v) = a.get(1) {
        match arr(cx, v).cloned() {
            Some(l) => {
                for (o, x) in opts.iter_mut().zip(&l) {
                    *o = to_u32(cx.to_num(x)?);
                }
            }
            None => {
                let n = to_u32(cx.to_num(v)?);
                opts.fill(n);
            }
        }
    }
    let all = opts.first().copied().unwrap_or(0);
    // Each element's fields are read once, before comparing.
    let mut rows = Vec::new();
    for (i, x) in items(cx, this).into_iter().enumerate() {
        let mut k = Vec::with_capacity(names.len());
        for n in &names {
            let key = cx.pkey(&x, &Value::Str(n.clone()))?;
            k.push(if x.is_nullish() { Value::Undefined } else { cx.get_pn(&x, &crate::props::Pn::public(key)).unwrap_or_default() });
        }
        rows.push((i, x, k));
    }
    let mut same = false;
    merge_sort(&mut rows, &mut |p, q| {
        for (j, o) in opts.iter().enumerate() {
            let r = order(cx, &p.2[j], &q.2[j], *o)?;
            if r != Ordering::Equal {
                return Ok(r);
            }
        }
        same = true;
        Ok(Ordering::Equal)
    })?;
    let v = if all & UNIQUE != 0 && same { None } else { Some(rows.into_iter().map(|r| (r.0, r.1)).collect()) };
    finish(cx, this, v, all)
}

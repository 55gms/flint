//! Vector.<T>: unboxed for int, uint and Number, values otherwise.

use flint_heap::ObjRef;

use crate::builtins::array;
use crate::natives::Pack;
use crate::object::{ClassId, NativeData, Ty, VecData, VecObj};
use crate::value::{Value, to_i32, to_u32};
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
class __AS3__.vec::Vector dynamic
class __AS3__.vec::Vector$object
 p length:uint fixed:Boolean
 m concat:* every:Boolean filter:* forEach:void indexOf:int join:String lastIndexOf:int map:* pop:* push:uint
 m reverse:* shift:* slice:* some:Boolean sort:* splice:* unshift:uint toString:String toLocaleString:String
 m insertAt:void removeAt:*
class __AS3__.vec::Vector$int < Vector$object
 m pop:int shift:int removeAt:int
class __AS3__.vec::Vector$uint < Vector$object
 m pop:uint shift:uint removeAt:uint
class __AS3__.vec::Vector$Number < Vector$object
 m pop:Number shift:Number removeAt:Number
",
    fns: &[
        ("Vector$object", init),
        ("Vector$object()", call),
        ("Vector$int()", call),
        ("Vector$uint()", call),
        ("Vector$Number()", call),
        ("Vector$object.length", length),
        ("Vector$object.length=", set_length),
        ("Vector$object.fixed", fixed),
        ("Vector$object.fixed=", set_fixed),
        ("Vector$object.concat", concat),
        ("Vector$object.every", array::every),
        ("Vector$object.filter", filter),
        ("Vector$object.forEach", array::for_each),
        ("Vector$object.indexOf", array::index_of),
        ("Vector$object.join", array::join),
        ("Vector$object.lastIndexOf", array::last_index_of),
        ("Vector$object.map", map),
        ("Vector$object.pop", pop),
        ("Vector$int.pop", pop),
        ("Vector$uint.pop", pop),
        ("Vector$Number.pop", pop),
        ("Vector$object.push", push),
        ("Vector$object.reverse", reverse),
        ("Vector$object.shift", shift),
        ("Vector$int.shift", shift),
        ("Vector$uint.shift", shift),
        ("Vector$Number.shift", shift),
        ("Vector$object.slice", slice),
        ("Vector$object.some", array::some),
        ("Vector$object.sort", sort),
        ("Vector$object.splice", splice),
        ("Vector$object.unshift", unshift),
        ("Vector$object.toString", array::to_string),
        ("Vector$object.toLocaleString", array::to_string),
        ("Vector$object.insertAt", insert_at),
        ("Vector$object.removeAt", remove_at),
        ("Vector$int.removeAt", remove_at),
        ("Vector$uint.removeAt", remove_at),
        ("Vector$Number.removeAt", remove_at),
    ],
    allocs: &[
        ("Vector$object", alloc),
    ],
};

fn elem(cx: &Cx, c: ClassId) -> Ty {
    cx.avm.class(c).elem.unwrap_or(Ty::Any)
}

fn data(cx: &Cx, c: ClassId) -> NativeData {
    match elem(cx, c) {
        Ty::Int => NativeData::VecInt(Box::new(VecData { v: Vec::new(), fixed: false })),
        Ty::Uint => NativeData::VecUint(Box::new(VecData { v: Vec::new(), fixed: false })),
        Ty::Number => NativeData::VecNumber(Box::new(VecData { v: Vec::new(), fixed: false })),
        ty => NativeData::VecObj(Box::new(VecObj { v: Vec::new(), fixed: false, ty })),
    }
}

fn alloc(cx: &mut Cx, c: ClassId) -> Res<NativeData> {
    Ok(data(cx, c))
}

macro_rules! with {
    ($cx:expr, $o:expr, $v:ident => $e:expr, $none:expr) => {
        match &mut $cx.avm.heap.get_mut($o).native {
            NativeData::VecObj($v) => $e,
            NativeData::VecInt($v) => $e,
            NativeData::VecUint($v) => $e,
            NativeData::VecNumber($v) => $e,
            _ => $none,
        }
    };
}

/// What a new element of this type is.
fn zero(t: Ty) -> Value {
    match t {
        Ty::Boolean => Value::Bool(false),
        Ty::Any => Value::Undefined,
        _ => Value::Null,
    }
}

fn resize(cx: &mut Cx, o: ObjRef, n: usize) {
    match &mut cx.avm.heap.get_mut(o).native {
        NativeData::VecObj(v) => {
            let z = zero(v.ty);
            v.v.resize(n, z);
        }
        NativeData::VecInt(v) => v.v.resize(n, 0),
        NativeData::VecUint(v) => v.v.resize(n, 0),
        NativeData::VecNumber(v) => v.v.resize(n, 0.0),
        _ => {}
    }
}

fn check(cx: &mut Cx, o: ObjRef) -> Res<()> {
    if with!(cx, o, v => v.fixed, false) {
        return Err(cx.range_error(1126, "Cannot change the length of a fixed Vector."));
    }
    Ok(())
}

fn init(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    let n = cx.uint(a, 0, 0)? as usize;
    if n > 1 << 27 {
        return Err(cx.error("MemoryError", 1000, "The system is out of memory."));
    }
    let f = cx.boolean(a, 1, false);
    resize(cx, o, n);
    with!(cx, o, v => v.fixed = f, ());
    Ok(Value::Undefined)
}

/// Puts coerced values into a fresh vector of a class.
fn build(cx: &mut Cx, c: ClassId, l: Vec<Value>) -> Res<Value> {
    let t = elem(cx, c);
    let mut v = Vec::with_capacity(l.len());
    for x in l {
        v.push(cx.coerce(x, t)?);
    }
    Ok(cx.avm.new_vector(t, v))
}

/// `Vector.<T>(array)`: `this` cannot say which class was called, so the
/// callee comes through `call_class`.
fn call(cx: &mut Cx, _: &Value, _: &[Value]) -> Res<Value> {
    Err(cx.type_error(1034, "Type Coercion failed."))
}

/// `Vector.<T>(x)` for the class `c`.
pub fn convert(cx: &mut Cx, c: ClassId, a: &[Value]) -> Res<Value> {
    let x = a.first().cloned().unwrap_or(Value::Null);
    if let Value::Obj(o) = &x {
        if cx.avm.heap.get(*o).class == c {
            return Ok(x);
        }
    }
    let ok = matches!(
        crate::props::native(cx, &x),
        Some(NativeData::Array(_) | NativeData::VecObj(_) | NativeData::VecInt(_) | NativeData::VecUint(_) | NativeData::VecNumber(_))
    );
    if !ok {
        let t = cx.avm.class_name(c);
        return Err(cx.type_error(1034, &format!("Type Coercion failed: cannot convert value to {t}.")));
    }
    let l = array::items(cx, &x);
    build(cx, c, l)
}

fn length(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    Ok(Value::Uint(with!(cx, o, v => v.v.len(), 0) as u32))
}

fn set_length(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    check(cx, o)?;
    let n = cx.uint(a, 0, 0)? as usize;
    if n > 1 << 27 {
        return Err(cx.error("MemoryError", 1000, "The system is out of memory."));
    }
    resize(cx, o, n);
    Ok(Value::Undefined)
}

fn fixed(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    Ok(Value::Bool(with!(cx, o, v => v.fixed, false)))
}

fn set_fixed(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    let f = cx.boolean(a, 0, false);
    with!(cx, o, v => v.fixed = f, ());
    Ok(Value::Undefined)
}

fn concat(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut v = array::items(cx, this);
    for x in a {
        v.extend(array::items(cx, x));
    }
    let c = cx.avm.class_of(this);
    build(cx, c, v)
}

fn filter(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut v = Vec::new();
    array::each(cx, this, a, |_, x, r| {
        if r.truthy() {
            v.push(x.clone());
        }
        Ok(true)
    })?;
    let c = cx.avm.class_of(this);
    build(cx, c, v)
}

fn map(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let mut v = Vec::new();
    array::each(cx, this, a, |_, _, r| {
        v.push(r);
        Ok(true)
    })?;
    let c = cx.avm.class_of(this);
    build(cx, c, v)
}

/// The value `pop` and `shift` of an empty vector give.
fn none(cx: &Cx, o: ObjRef) -> Value {
    match &cx.avm.heap.get(o).native {
        NativeData::VecInt(_) => Value::Int(0),
        NativeData::VecUint(_) => Value::Uint(0),
        NativeData::VecNumber(_) => Value::Number(0.0),
        NativeData::VecObj(v) => zero(v.ty),
        _ => Value::Undefined,
    }
}

fn pop(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    check(cx, o)?;
    Ok(with!(cx, o, v => v.v.pop().map(Value::from), None).unwrap_or_else(|| none(cx, o)))
}

fn shift(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    check(cx, o)?;
    Ok(with!(cx, o, v => if v.v.is_empty() { None } else { Some(Value::from(v.v.remove(0))) }, None)
        .unwrap_or_else(|| none(cx, o)))
}

fn insert(cx: &mut Cx, o: ObjRef, at: usize, remove: usize, new: &[Value]) -> Res<Vec<Value>> {
    let c = cx.avm.heap.get(o).class;
    let t = elem(cx, c);
    let mut l = Vec::with_capacity(new.len());
    for x in new {
        l.push(cx.coerce(x.clone(), t)?);
    }
    let r = at..at + remove;
    Ok(match &mut cx.avm.heap.get_mut(o).native {
        NativeData::VecObj(v) => v.v.splice(r, l).collect(),
        NativeData::VecInt(v) => {
            v.v.splice(r, l.iter().map(|x| to_i32(x.prim_number()))).map(Value::Int).collect()
        }
        NativeData::VecUint(v) => {
            v.v.splice(r, l.iter().map(|x| to_u32(x.prim_number()))).map(Value::Uint).collect()
        }
        NativeData::VecNumber(v) => v.v.splice(r, l.iter().map(|x| x.prim_number())).map(Value::Number).collect(),
        _ => Vec::new(),
    })
}

fn push(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    check(cx, o)?;
    let n = with!(cx, o, v => v.v.len(), 0);
    insert(cx, o, n, 0, a)?;
    Ok(Value::Uint((n + a.len()) as u32))
}

fn unshift(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    check(cx, o)?;
    insert(cx, o, 0, 0, a)?;
    Ok(Value::Uint(with!(cx, o, v => v.v.len(), 0) as u32))
}

fn insert_at(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    check(cx, o)?;
    let n = with!(cx, o, v => v.v.len(), 0);
    let i = array::at(cx.num(a, 0, 0.0)?, n);
    insert(cx, o, i, 0, a.get(1..2).unwrap_or(&[]))?;
    Ok(Value::Undefined)
}

fn remove_at(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    check(cx, o)?;
    let n = with!(cx, o, v => v.v.len(), 0);
    let i = cx.num(a, 0, 0.0)?;
    let i = if i < 0.0 { i + n as f64 } else { i };
    if i < 0.0 || i >= n as f64 {
        return Err(cx.range_error(1125, &format!("The index {i} is out of range {n}.")));
    }
    Ok(insert(cx, o, i as usize, 1, &[])?.pop().unwrap_or_default())
}

fn reverse(cx: &mut Cx, this: &Value, _: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    with!(cx, o, v => v.v.reverse(), ());
    Ok(this.clone())
}

fn slice(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let v = array::items(cx, this);
    let b = array::at(cx.num(a, 0, 0.0)?, v.len());
    let e = array::at(cx.num(a, 1, 16777215.0)?, v.len());
    let r = if b < e { v[b..e].to_vec() } else { Vec::new() };
    let c = cx.avm.class_of(this);
    build(cx, c, r)
}

fn splice(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    let n = with!(cx, o, v => v.v.len(), 0);
    let b = array::at(cx.num(a, 0, 0.0)?, n);
    let c = cx.num(a, 1, f64::INFINITY)?;
    let c = if c.is_nan() { 0 } else { c.clamp(0.0, (n - b) as f64) as usize };
    let new = a.get(2..).unwrap_or(&[]);
    if new.len() != c {
        check(cx, o)?;
    }
    let gone = insert(cx, o, b, c, new)?;
    let class = cx.avm.class_of(this);
    build(cx, class, gone)
}

fn sort(cx: &mut Cx, this: &Value, a: &[Value]) -> Res<Value> {
    let o = cx.this_obj(this)?;
    let (f, opt) = match a.first() {
        Some(f) if cx.is_callable(f) => (Some(f.clone()), 0),
        Some(v) => (None, to_u32(cx.to_num(v)?)),
        None => (None, 0),
    };
    let v = array::items(cx, this);
    if let Some(r) = array::sort_values(cx, v, f.as_ref(), opt)? {
        let l: Vec<Value> = r.into_iter().map(|x| x.1).collect();
        let n = l.len();
        insert(cx, o, 0, n, &l)?;
    }
    Ok(this.clone())
}

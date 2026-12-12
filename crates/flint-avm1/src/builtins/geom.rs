//! flash.geom: Point, Rectangle, Matrix, ColorTransform and Transform.

use crate::builtins::{arg, num};
use crate::object::{Kind, Native};
use crate::value::{Value, f64_to_string};
use crate::{Avm1, Avm1Host, Res};

type R = Res<Value>;

/// `_global.flash.<name>`, created on first use.
pub fn package(avm: &mut Avm1, name: &str) -> flint_heap::ObjRef {
    let g = avm.global;
    let flash = match avm.get_own(g, "flash") {
        Some(Value::Object(o)) => o,
        _ => {
            let o = avm.new_object();
            avm.define(g, "flash", Value::Object(o), crate::object::DONT_ENUM);
            o
        }
    };
    match avm.get_own(flash, name) {
        Some(Value::Object(o)) => o,
        _ => {
            let o = avm.new_object();
            avm.define(flash, name, Value::Object(o), 0);
            o
        }
    }
}

fn get(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value, k: &str) -> Res<f64> {
    let Value::Object(o) = this else {
        return Ok(f64::NAN);
    };
    let v = avm.get_str(h, *o, k)?;
    avm.to_number(h, &v)
}

fn set(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value, k: &str, v: f64) -> Res<()> {
    if let Value::Object(o) = this {
        avm.set_str(h, *o, k, Value::Number(v))?;
    }
    Ok(())
}

fn new_of(avm: &mut Avm1, h: &mut dyn Avm1Host, proto: flint_heap::ObjRef, fields: &[(&str, f64)]) -> R {
    let o = avm.alloc(Some(proto), Kind::Plain);
    for (k, v) in fields {
        avm.set_str(h, o, k, Value::Number(*v))?;
    }
    Ok(Value::Object(o))
}

fn arg_or(avm: &mut Avm1, h: &mut dyn Avm1Host, args: &[Value], i: usize, d: f64) -> Res<f64> {
    if args.get(i).is_none_or(|v| matches!(v, Value::Undefined)) {
        return Ok(d);
    }
    num(avm, h, args, i)
}

// ---- Point ----

fn point_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let x = arg_or(avm, h, args, 0, 0.0)?;
    let y = arg_or(avm, h, args, 1, 0.0)?;
    set(avm, h, &this, "x", x)?;
    set(avm, h, &this, "y", y)?;
    Ok(this)
}

fn point(avm: &mut Avm1, h: &mut dyn Avm1Host, x: f64, y: f64) -> R {
    let p = avm.protos.point;
    new_of(avm, h, p, &[("x", x), ("y", y)])
}

fn xy(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<(f64, f64)> {
    Ok((get(avm, h, v, "x")?, get(avm, h, v, "y")?))
}

fn point_add(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let (a, b) = (xy(avm, h, &this)?, xy(avm, h, &arg(args, 0))?);
    point(avm, h, a.0 + b.0, a.1 + b.1)
}

fn point_subtract(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let (a, b) = (xy(avm, h, &this)?, xy(avm, h, &arg(args, 0))?);
    point(avm, h, a.0 - b.0, a.1 - b.1)
}

fn point_clone(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let a = xy(avm, h, &this)?;
    point(avm, h, a.0, a.1)
}

fn point_equals(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let (a, b) = (xy(avm, h, &this)?, xy(avm, h, &arg(args, 0))?);
    Ok(Value::Bool(a == b))
}

fn point_offset(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let a = xy(avm, h, &this)?;
    let dx = num(avm, h, args, 0)?;
    let dy = num(avm, h, args, 1)?;
    set(avm, h, &this, "x", a.0 + dx)?;
    set(avm, h, &this, "y", a.1 + dy)?;
    Ok(Value::Undefined)
}

fn point_normalize(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let a = xy(avm, h, &this)?;
    let l = num(avm, h, args, 0)?;
    let len = (a.0 * a.0 + a.1 * a.1).sqrt();
    if len > 0.0 {
        set(avm, h, &this, "x", a.0 / len * l)?;
        set(avm, h, &this, "y", a.1 / len * l)?;
    }
    Ok(Value::Undefined)
}

fn point_length(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let a = xy(avm, h, &this)?;
    Ok(Value::Number((a.0 * a.0 + a.1 * a.1).sqrt()))
}

fn point_to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let a = xy(avm, h, &this)?;
    Ok(Value::from(format!("(x={}, y={})", f64_to_string(a.0), f64_to_string(a.1))))
}

fn point_distance(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> R {
    let (a, b) = (xy(avm, h, &arg(args, 0))?, xy(avm, h, &arg(args, 1))?);
    Ok(Value::Number(((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()))
}

fn point_interpolate(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> R {
    let (a, b) = (xy(avm, h, &arg(args, 0))?, xy(avm, h, &arg(args, 1))?);
    let f = num(avm, h, args, 2)?;
    point(avm, h, b.0 + (a.0 - b.0) * f, b.1 + (a.1 - b.1) * f)
}

fn point_polar(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> R {
    let l = num(avm, h, args, 0)?;
    let a = num(avm, h, args, 1)?;
    point(avm, h, l * a.cos(), l * a.sin())
}

// ---- Rectangle ----

fn rect_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    for (i, k) in ["x", "y", "width", "height"].iter().enumerate() {
        let v = arg_or(avm, h, args, i, 0.0)?;
        set(avm, h, &this, k, v)?;
    }
    Ok(this)
}

fn rect_of(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<(f64, f64, f64, f64)> {
    Ok((get(avm, h, v, "x")?, get(avm, h, v, "y")?, get(avm, h, v, "width")?, get(avm, h, v, "height")?))
}

fn rect(avm: &mut Avm1, h: &mut dyn Avm1Host, r: (f64, f64, f64, f64)) -> R {
    let p = avm.protos.rectangle;
    new_of(avm, h, p, &[("x", r.0), ("y", r.1), ("width", r.2), ("height", r.3)])
}

fn rect_clone(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    rect(avm, h, r)
}

fn rect_contains(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    let x = num(avm, h, args, 0)?;
    let y = num(avm, h, args, 1)?;
    Ok(Value::Bool(x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3))
}

fn rect_contains_point(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let (x, y) = xy(avm, h, &arg(args, 0))?;
    rect_contains(avm, h, this, &[Value::Number(x), Value::Number(y)])
}

fn rect_intersects(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let a = rect_of(avm, h, &this)?;
    let b = rect_of(avm, h, &arg(args, 0))?;
    Ok(Value::Bool(a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3))
}

fn rect_intersection(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let a = rect_of(avm, h, &this)?;
    let b = rect_of(avm, h, &arg(args, 0))?;
    let x0 = a.0.max(b.0);
    let y0 = a.1.max(b.1);
    let x1 = (a.0 + a.2).min(b.0 + b.2);
    let y1 = (a.1 + a.3).min(b.1 + b.3);
    if x1 <= x0 || y1 <= y0 {
        return rect(avm, h, (0.0, 0.0, 0.0, 0.0));
    }
    rect(avm, h, (x0, y0, x1 - x0, y1 - y0))
}

fn rect_union(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let a = rect_of(avm, h, &this)?;
    let b = rect_of(avm, h, &arg(args, 0))?;
    let x0 = a.0.min(b.0);
    let y0 = a.1.min(b.1);
    let x1 = (a.0 + a.2).max(b.0 + b.2);
    let y1 = (a.1 + a.3).max(b.1 + b.3);
    rect(avm, h, (x0, y0, x1 - x0, y1 - y0))
}

fn rect_is_empty(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    Ok(Value::Bool(!(r.2 > 0.0 && r.3 > 0.0)))
}

fn rect_set_empty(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    for k in ["x", "y", "width", "height"] {
        set(avm, h, &this, k, 0.0)?;
    }
    Ok(Value::Undefined)
}

fn rect_offset(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    let dx = num(avm, h, args, 0)?;
    let dy = num(avm, h, args, 1)?;
    set(avm, h, &this, "x", r.0 + dx)?;
    set(avm, h, &this, "y", r.1 + dy)?;
    Ok(Value::Undefined)
}

fn rect_inflate(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    let dx = num(avm, h, args, 0)?;
    let dy = num(avm, h, args, 1)?;
    set(avm, h, &this, "x", r.0 - dx)?;
    set(avm, h, &this, "y", r.1 - dy)?;
    set(avm, h, &this, "width", r.2 + 2.0 * dx)?;
    set(avm, h, &this, "height", r.3 + 2.0 * dy)?;
    Ok(Value::Undefined)
}

fn rect_to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    Ok(Value::from(format!(
        "(x={}, y={}, w={}, h={})",
        f64_to_string(r.0),
        f64_to_string(r.1),
        f64_to_string(r.2),
        f64_to_string(r.3)
    )))
}

macro_rules! rect_get {
    ($name:ident, $f:expr) => {
        fn $name(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
            let r = rect_of(avm, h, &this)?;
            let f: fn((f64, f64, f64, f64)) -> f64 = $f;
            Ok(Value::Number(f(r)))
        }
    };
}
rect_get!(rect_left, |r| r.0);
rect_get!(rect_top, |r| r.1);
rect_get!(rect_right, |r| r.0 + r.2);
rect_get!(rect_bottom, |r| r.1 + r.3);

fn rect_set_left(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    let v = num(avm, h, args, 0)?;
    set(avm, h, &this, "width", r.2 + r.0 - v)?;
    set(avm, h, &this, "x", v)?;
    Ok(Value::Undefined)
}

fn rect_set_top(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    let v = num(avm, h, args, 0)?;
    set(avm, h, &this, "height", r.3 + r.1 - v)?;
    set(avm, h, &this, "y", v)?;
    Ok(Value::Undefined)
}

fn rect_set_right(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    let v = num(avm, h, args, 0)?;
    set(avm, h, &this, "width", v - r.0)?;
    Ok(Value::Undefined)
}

fn rect_set_bottom(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let r = rect_of(avm, h, &this)?;
    let v = num(avm, h, args, 0)?;
    set(avm, h, &this, "height", v - r.1)?;
    Ok(Value::Undefined)
}

// ---- Matrix ----

const MK: [&str; 6] = ["a", "b", "c", "d", "tx", "ty"];

fn mat_of(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<[f64; 6]> {
    let mut m = [0.0; 6];
    for (i, k) in MK.iter().enumerate() {
        m[i] = get(avm, h, v, k)?;
    }
    Ok(m)
}

fn mat_store(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value, m: [f64; 6]) -> Res<()> {
    for (i, k) in MK.iter().enumerate() {
        set(avm, h, this, k, m[i])?;
    }
    Ok(())
}

fn mat_mul(m: [f64; 6], n: [f64; 6]) -> [f64; 6] {
    // m then n.
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

fn mat_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    if !args.is_empty() {
        for (i, x) in m.iter_mut().enumerate() {
            *x = arg_or(avm, h, args, i, if i == 0 || i == 3 { 1.0 } else { 0.0 })?;
        }
    }
    mat_store(avm, h, &this, m)?;
    Ok(this)
}

fn mat_new(avm: &mut Avm1, h: &mut dyn Avm1Host, m: [f64; 6]) -> R {
    let p = avm.protos.matrix;
    let o = Value::Object(avm.alloc(Some(p), Kind::Plain));
    mat_store(avm, h, &o, m)?;
    Ok(o)
}

fn mat_clone(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let m = mat_of(avm, h, &this)?;
    mat_new(avm, h, m)
}

fn mat_identity(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    mat_store(avm, h, &this, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0])?;
    Ok(Value::Undefined)
}

fn mat_concat(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let m = mat_of(avm, h, &this)?;
    let n = mat_of(avm, h, &arg(args, 0))?;
    mat_store(avm, h, &this, mat_mul(m, n))?;
    Ok(Value::Undefined)
}

fn mat_translate(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let mut m = mat_of(avm, h, &this)?;
    m[4] += num(avm, h, args, 0)?;
    m[5] += num(avm, h, args, 1)?;
    mat_store(avm, h, &this, m)?;
    Ok(Value::Undefined)
}

fn mat_scale(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let m = mat_of(avm, h, &this)?;
    let sx = num(avm, h, args, 0)?;
    let sy = num(avm, h, args, 1)?;
    mat_store(avm, h, &this, mat_mul(m, [sx, 0.0, 0.0, sy, 0.0, 0.0]))?;
    Ok(Value::Undefined)
}

fn mat_rotate(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let m = mat_of(avm, h, &this)?;
    let (s, c) = num(avm, h, args, 0)?.sin_cos();
    mat_store(avm, h, &this, mat_mul(m, [c, s, -s, c, 0.0, 0.0]))?;
    Ok(Value::Undefined)
}

fn mat_invert(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let m = mat_of(avm, h, &this)?;
    let det = m[0] * m[3] - m[1] * m[2];
    let inv = if det == 0.0 {
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
    } else {
        let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
        [a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])]
    };
    mat_store(avm, h, &this, inv)?;
    Ok(Value::Undefined)
}

fn mat_transform_point(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let m = mat_of(avm, h, &this)?;
    let (x, y) = xy(avm, h, &arg(args, 0))?;
    point(avm, h, m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn mat_delta_transform_point(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let m = mat_of(avm, h, &this)?;
    let (x, y) = xy(avm, h, &arg(args, 0))?;
    point(avm, h, m[0] * x + m[2] * y, m[1] * x + m[3] * y)
}

fn mat_create_box(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let sx = num(avm, h, args, 0)?;
    let sy = num(avm, h, args, 1)?;
    let r = arg_or(avm, h, args, 2, 0.0)?;
    let tx = arg_or(avm, h, args, 3, 0.0)?;
    let ty = arg_or(avm, h, args, 4, 0.0)?;
    let (s, c) = r.sin_cos();
    mat_store(avm, h, &this, [sx * c, sx * s, -sy * s, sy * c, tx, ty])?;
    Ok(Value::Undefined)
}

fn mat_create_gradient_box(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let w = num(avm, h, args, 0)?;
    let hh = num(avm, h, args, 1)?;
    let r = arg_or(avm, h, args, 2, 0.0)?;
    let tx = arg_or(avm, h, args, 3, 0.0)?;
    let ty = arg_or(avm, h, args, 4, 0.0)?;
    let m = crate::builtins::movieclip::gradient_box(w, hh, r, tx + w / 2.0, ty + hh / 2.0);
    mat_store(avm, h, &this, m)?;
    Ok(Value::Undefined)
}

fn mat_to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let m = mat_of(avm, h, &this)?;
    Ok(Value::from(format!(
        "(a={}, b={}, c={}, d={}, tx={}, ty={})",
        f64_to_string(m[0]),
        f64_to_string(m[1]),
        f64_to_string(m[2]),
        f64_to_string(m[3]),
        f64_to_string(m[4]),
        f64_to_string(m[5])
    )))
}

// ---- ColorTransform ----

const CK: [&str; 8] = [
    "redMultiplier",
    "greenMultiplier",
    "blueMultiplier",
    "alphaMultiplier",
    "redOffset",
    "greenOffset",
    "blueOffset",
    "alphaOffset",
];

pub fn ct_of(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<[f64; 8]> {
    let mut c = [0.0; 8];
    for (i, k) in CK.iter().enumerate() {
        c[i] = get(avm, h, v, k)?;
    }
    Ok(c)
}

fn ct_store(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value, c: [f64; 8]) -> Res<()> {
    for (i, k) in CK.iter().enumerate() {
        set(avm, h, this, k, c[i])?;
    }
    Ok(())
}

fn ct_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let mut c = [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    if args.len() >= 8 {
        for (i, x) in c.iter_mut().enumerate() {
            *x = num(avm, h, args, i)?;
        }
    }
    ct_store(avm, h, &this, c)?;
    Ok(this)
}

/// `this` after `other`.
fn ct_concat(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let a = ct_of(avm, h, &this)?;
    let b = ct_of(avm, h, &arg(args, 0))?;
    let mut c = [0.0; 8];
    for i in 0..4 {
        c[i] = a[i] * b[i];
        c[i + 4] = a[i + 4] + a[i] * b[i + 4];
    }
    ct_store(avm, h, &this, c)?;
    Ok(Value::Undefined)
}

fn ct_get_rgb(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let c = ct_of(avm, h, &this)?;
    Ok(Value::Number((((c[4] as i32) << 16) | ((c[5] as i32) << 8) | c[6] as i32) as f64))
}

fn ct_set_rgb(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let v = crate::value::to_u32(num(avm, h, args, 0)?);
    let mut c = ct_of(avm, h, &this)?;
    c[..3].fill(0.0);
    c[4] = ((v >> 16) & 0xff) as f64;
    c[5] = ((v >> 8) & 0xff) as f64;
    c[6] = (v & 0xff) as f64;
    ct_store(avm, h, &this, c)?;
    Ok(Value::Undefined)
}

fn ct_to_string(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let c = ct_of(avm, h, &this)?;
    let parts: Vec<String> = CK.iter().zip(c).map(|(k, v)| format!("{k}={}", f64_to_string(v))).collect();
    Ok(Value::from(format!("({})", parts.join(", "))))
}

// ---- Transform ----

pub fn transform_new(avm: &mut Avm1, target: Option<crate::DisplayId>) -> Value {
    let p = avm.protos.transform;
    Value::Object(avm.alloc(Some(p), Kind::Native(Box::new(Native::Transform { target }))))
}

pub fn transform_target(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Option<crate::DisplayId> {
    match avm.native(v) {
        Some(Native::Transform { target: Some(t) }) => Some(*t).filter(|t| h.alive(*t)),
        _ => None,
    }
}

fn tf_construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let target = avm.target_value(h, &arg(args, 0))?;
    if let Value::Object(o) = this {
        avm.heap.get_mut(o).kind = Kind::Native(Box::new(Native::Transform { target }));
    }
    Ok(this)
}

fn tf_matrix(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    match transform_target(avm, h, &this) {
        Some(t) => {
            let m = h.matrix(t, false);
            mat_new(avm, h, m)
        }
        None => Ok(Value::Undefined),
    }
}

fn tf_world_matrix(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    match transform_target(avm, h, &this) {
        Some(t) => {
            let m = h.matrix(t, true);
            mat_new(avm, h, m)
        }
        None => Ok(Value::Undefined),
    }
}

fn tf_set_matrix(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    if let (Some(t), Value::Object(_)) = (transform_target(avm, h, &this), &v) {
        let m = mat_of(avm, h, &v)?;
        if m.iter().all(|x| x.is_finite()) {
            h.set_matrix(t, m);
        }
    }
    Ok(Value::Undefined)
}

fn tf_color(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let Some(t) = transform_target(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let c = h.color_transform(t);
    let p = avm.protos.color_transform;
    let o = Value::Object(avm.alloc(Some(p), Kind::Plain));
    ct_store(avm, h, &o, c)?;
    Ok(o)
}

fn tf_set_color(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> R {
    let v = arg(args, 0);
    if let (Some(t), Value::Object(_)) = (transform_target(avm, h, &this), &v) {
        let c = ct_of(avm, h, &v)?;
        if c.iter().all(|x| x.is_finite()) {
            h.set_color_transform(t, c);
        }
    }
    Ok(Value::Undefined)
}

fn tf_pixel_bounds(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> R {
    let Some(t) = transform_target(avm, h, &this) else {
        return Ok(Value::Undefined);
    };
    let (x0, y0, x1, y1) = h.bounds(t, None);
    let m = h.matrix(t, true);
    let xs = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
    let lo = xs.iter().fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
    let hi = xs.iter().fold((f64::MIN, f64::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
    let p = avm.protos.rectangle;
    new_of(avm, h, p, &[("x", lo.0.floor()), ("y", lo.1.floor()), ("width", hi.0.ceil() - lo.0.floor()), ("height", hi.1.ceil() - lo.1.floor())])
}

pub fn init(avm: &mut Avm1) {
    let ns = package(avm, "geom");
    let p = avm.protos.point;
    let c = avm.new_class(point_construct, Some(point_construct), p);
    for (n, f) in [
        ("add", point_add as crate::NativeFn),
        ("subtract", point_subtract),
        ("clone", point_clone),
        ("equals", point_equals),
        ("offset", point_offset),
        ("normalize", point_normalize),
        ("toString", point_to_string),
    ] {
        avm.define_fn(p, n, f);
    }
    avm.define_accessor(p, "length", point_length, None);
    avm.define_fn(c, "distance", point_distance);
    avm.define_fn(c, "interpolate", point_interpolate);
    avm.define_fn(c, "polar", point_polar);
    avm.define(ns, "Point", Value::Object(c), 0);

    let p = avm.protos.rectangle;
    let c = avm.new_class(rect_construct, Some(rect_construct), p);
    for (n, f) in [
        ("clone", rect_clone as crate::NativeFn),
        ("contains", rect_contains),
        ("containsPoint", rect_contains_point),
        ("intersects", rect_intersects),
        ("intersection", rect_intersection),
        ("union", rect_union),
        ("isEmpty", rect_is_empty),
        ("setEmpty", rect_set_empty),
        ("offset", rect_offset),
        ("inflate", rect_inflate),
        ("toString", rect_to_string),
    ] {
        avm.define_fn(p, n, f);
    }
    avm.define_accessor(p, "left", rect_left, Some(rect_set_left));
    avm.define_accessor(p, "top", rect_top, Some(rect_set_top));
    avm.define_accessor(p, "right", rect_right, Some(rect_set_right));
    avm.define_accessor(p, "bottom", rect_bottom, Some(rect_set_bottom));
    avm.define(ns, "Rectangle", Value::Object(c), 0);

    let p = avm.protos.matrix;
    let c = avm.new_class(mat_construct, Some(mat_construct), p);
    for (n, f) in [
        ("clone", mat_clone as crate::NativeFn),
        ("identity", mat_identity),
        ("concat", mat_concat),
        ("translate", mat_translate),
        ("scale", mat_scale),
        ("rotate", mat_rotate),
        ("invert", mat_invert),
        ("transformPoint", mat_transform_point),
        ("deltaTransformPoint", mat_delta_transform_point),
        ("createBox", mat_create_box),
        ("createGradientBox", mat_create_gradient_box),
        ("toString", mat_to_string),
    ] {
        avm.define_fn(p, n, f);
    }
    avm.define(ns, "Matrix", Value::Object(c), 0);

    let p = avm.protos.color_transform;
    let c = avm.new_class(ct_construct, Some(ct_construct), p);
    avm.define_fn(p, "concat", ct_concat);
    avm.define_fn(p, "toString", ct_to_string);
    avm.define_accessor(p, "rgb", ct_get_rgb, Some(ct_set_rgb));
    avm.define(ns, "ColorTransform", Value::Object(c), 0);

    let p = avm.protos.transform;
    let c = avm.new_class(tf_construct, Some(tf_construct), p);
    avm.define_accessor(p, "matrix", tf_matrix, Some(tf_set_matrix));
    avm.define_accessor(p, "concatenatedMatrix", tf_world_matrix, None);
    avm.define_accessor(p, "colorTransform", tf_color, Some(tf_set_color));
    avm.define_accessor(p, "pixelBounds", tf_pixel_bounds, None);
    avm.define(ns, "Transform", Value::Object(c), 0);
}

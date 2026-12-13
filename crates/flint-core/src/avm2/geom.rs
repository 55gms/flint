//! flash.geom and flash.filters: plain value objects, and their conversion
//! to what the renderer takes.

use flint_avm1::Avm1Host;
use flint_avm2::value::number_to_string as ns;
use flint_avm2::{Cx, Pack, Res, Value};
use flint_swf::{Filter, Rgba};

use super::events::native_class;
use super::{node_of, pl};
use crate::avm::pack;
use crate::geom::ColorTransform;

const U: Res<Value> = Ok(Value::Undefined);

/// A constructor whose arguments are the class's own fields in order.
pub fn fill(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let c = cx.avm.class_of(t);
    let n = native_class(cx, c);
    let first = match cx.avm.class(n).super_class {
        Some(s) => cx.avm.class(s).slots.len(),
        None => 0,
    };
    let len = cx.avm.class(n).slots.len();
    for (i, v) in a.iter().enumerate() {
        let s = first + i;
        if s < len {
            let v = cx.coerce_slot(c, s as u32, v.clone())?;
            cx.set_slot(t, s, v);
        }
    }
    U
}

fn values(cx: &mut Cx, class: &str, v: &[f64]) -> Res<Value> {
    let c = cx.avm.native_class(class);
    let o = cx.allocate(c)?;
    for (i, x) in v.iter().enumerate() {
        cx.set_slot(&o, i, Value::Number(*x));
    }
    Ok(o)
}

fn set(cx: &mut Cx, o: &Value, v: &[f64]) {
    for (i, x) in v.iter().enumerate() {
        cx.set_slot(o, i, Value::Number(*x));
    }
}

fn get<const N: usize>(cx: &Cx, o: &Value) -> [f64; N] {
    std::array::from_fn(|i| cx.slot_num(o, i))
}

fn read<const N: usize>(cx: &Cx, v: &Value, class: &str) -> Option<[f64; N]> {
    (matches!(v, Value::Obj(_)) && cx.is(v, class)).then(|| get(cx, v))
}

/// The argument as a geometry object's numbers, or the error for null.
fn arg<const N: usize>(cx: &mut Cx, a: &[Value], i: usize) -> Res<[f64; N]> {
    match a.get(i) {
        Some(v @ Value::Obj(_)) => Ok(get(cx, v)),
        _ => Err(cx.null_error(&Value::Null)),
    }
}

pub fn point(cx: &mut Cx, x: f64, y: f64) -> Res<Value> {
    values(cx, "Point", &[x, y])
}
pub fn rect(cx: &mut Cx, x: f64, y: f64, w: f64, h: f64) -> Res<Value> {
    values(cx, "Rectangle", &[x, y, w, h])
}
pub fn matrix(cx: &mut Cx, m: [f64; 6]) -> Res<Value> {
    values(cx, "Matrix", &m)
}
pub fn read_point(cx: &Cx, v: &Value) -> Option<(f64, f64)> {
    read::<2>(cx, v, "Point").map(|p| (p[0], p[1]))
}
/// x, y, width and height.
pub fn read_rect(cx: &Cx, v: &Value) -> Option<[f64; 4]> {
    read(cx, v, "Rectangle")
}
pub fn read_matrix(cx: &Cx, v: &Value) -> Option<[f64; 6]> {
    read(cx, v, "Matrix")
}
/// The multipliers, then the offsets.
pub fn read_cxform(cx: &Cx, v: &Value) -> Option<[f64; 8]> {
    read(cx, v, "ColorTransform")
}

/// `a` then `b`, as points go.
fn mat_mul(a: &[f64; 6], b: &[f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply(m: &[f64; 6], x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn mat_invert(m: &[f64; 6]) -> [f64; 6] {
    let d = m[0] * m[3] - m[1] * m[2];
    if d == 0.0 {
        return [0.0, 0.0, 0.0, 0.0, -m[4], -m[5]];
    }
    let (a, b, c, e) = (m[3] / d, -m[1] / d, -m[2] / d, m[0] / d);
    [a, b, c, e, -(a * m[4] + c * m[5]), -(b * m[4] + e * m[5])]
}

fn create_box(sx: f64, sy: f64, r: f64, tx: f64, ty: f64) -> [f64; 6] {
    let (s, c) = r.sin_cos();
    if r == 0.0 { [sx, 0.0, 0.0, sy, tx, ty] } else { [c * sx, s * sy, -s * sx, c * sy, tx, ty] }
}

fn rect_empty(r: &[f64; 4]) -> bool {
    !(r[2] > 0.0 && r[3] > 0.0)
}

fn edges(r: &[f64; 4]) -> [f64; 4] {
    [r[0], r[1], r[0] + r[2], r[1] + r[3]]
}

fn intersect(a: &[f64; 4], b: &[f64; 4]) -> [f64; 4] {
    if rect_empty(a) || rect_empty(b) {
        return [0.0; 4];
    }
    let (a, b) = (edges(a), edges(b));
    let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    if r[2] <= r[0] || r[3] <= r[1] { [0.0; 4] } else { [r[0], r[1], r[2] - r[0], r[3] - r[1]] }
}

fn nums(cx: &mut Cx, a: &[Value], def: &[f64]) -> Res<Vec<f64>> {
    let mut v = Vec::with_capacity(def.len());
    for (i, d) in def.iter().enumerate() {
        v.push(cx.num(a, i, *d)?);
    }
    Ok(v)
}

fn rgba(color: f64, alpha: f64) -> Rgba {
    crate::drawing::rgba(flint_avm2::value::to_u32(color), alpha * 100.0)
}

// Filters. Their fields are read by position, in declaration order.

/// The renderer's filter for a filter object.
pub fn filter_of(cx: &mut Cx, v: &Value) -> Res<Option<Filter>> {
    if v.is_nullish() {
        return Ok(None);
    }
    let s = |i: usize| cx.slot_num(v, i) as f32;
    let f = |i: usize| cx.slot(v, i).truthy();
    let q = |i: usize| cx.slot_num(v, i).clamp(0.0, 15.0) as u8;
    let blur = |i: usize| (cx.slot_num(v, i) as f32).clamp(0.0, 255.0);
    let kind = |i: usize| match cx.slot(v, i) {
        Value::Str(s) => s.to_string(),
        _ => String::new(),
    };
    let stops = |i: usize| -> Vec<(u8, Rgba)> {
        let l = |k: usize| flint_avm2::builtins::array::items(cx, &cx.slot(v, k));
        let (c, a, r) = (l(i), l(i + 1), l(i + 2));
        c.iter()
            .enumerate()
            .map(|(i, c)| {
                let al = a.get(i).map_or(1.0, |v| v.prim_number());
                (r.get(i).map_or(0.0, |v| v.prim_number()) as u8, rgba(c.prim_number(), al))
            })
            .collect()
    };
    Ok(Some(if cx.is(v, "BlurFilter") {
        Filter::Blur { blur_x: blur(0), blur_y: blur(1), passes: q(2) }
    } else if cx.is(v, "DropShadowFilter") {
        Filter::DropShadow {
            color: rgba(s(2) as f64, s(3) as f64),
            blur_x: blur(4),
            blur_y: blur(5),
            angle: s(1).to_radians(),
            distance: s(0),
            strength: s(6),
            inner: f(8),
            knockout: f(9),
            composite_source: !f(10),
            passes: q(7),
        }
    } else if cx.is(v, "GlowFilter") {
        Filter::Glow {
            color: rgba(s(0) as f64, s(1) as f64),
            blur_x: blur(2),
            blur_y: blur(3),
            strength: s(4),
            inner: f(6),
            knockout: f(7),
            composite_source: true,
            passes: q(5),
        }
    } else if cx.is(v, "ColorMatrixFilter") {
        let m = flint_avm2::builtins::array::items(cx, &cx.slot(v, 0));
        let mut x = [0.0; 20];
        for (i, v) in m.iter().take(20).enumerate() {
            x[i] = v.prim_number() as f32;
        }
        Filter::ColorMatrix { matrix: x }
    } else if cx.is(v, "BevelFilter") {
        let k = kind(10);
        Filter::Bevel {
            highlight: rgba(s(2) as f64, s(3) as f64),
            shadow: rgba(s(4) as f64, s(5) as f64),
            blur_x: blur(6),
            blur_y: blur(7),
            angle: s(1).to_radians(),
            distance: s(0),
            strength: s(8),
            inner: k == "inner",
            knockout: f(11),
            composite_source: true,
            on_top: k == "full",
            passes: q(9),
        }
    } else if cx.is(v, "GradientGlowFilter") || cx.is(v, "GradientBevelFilter") {
        let k = kind(9);
        let (stops, blur_x, blur_y, angle, distance, strength, passes) = (stops(2), blur(5), blur(6), s(1).to_radians(), s(0), s(7), q(8));
        let (inner, knockout, on_top) = (k == "inner", f(10), k == "full");
        if cx.is(v, "GradientGlowFilter") {
            Filter::GradientGlow { stops, blur_x, blur_y, angle, distance, strength, inner, knockout, composite_source: true, on_top, passes }
        } else {
            Filter::GradientBevel { stops, blur_x, blur_y, angle, distance, strength, inner, knockout, composite_source: true, on_top, passes }
        }
    } else if cx.is(v, "ConvolutionFilter") {
        let m = flint_avm2::builtins::array::items(cx, &cx.slot(v, 2));
        Filter::Convolution {
            matrix_x: q(0),
            matrix_y: q(1),
            divisor: s(3),
            bias: s(4),
            matrix: m.iter().map(|v| v.prim_number() as f32).collect(),
            default_color: rgba(s(7) as f64, s(8) as f64),
            clamp: f(6),
            preserve_alpha: f(5),
        }
    } else {
        return Ok(None);
    }))
}

/// The filter object for a filter a timeline or a script set.
pub fn filter_obj(cx: &mut Cx, f: &Filter) -> Res<Value> {
    let n = |v: f32| Value::Number(v as f64);
    let rgb = |c: &Rgba| Value::Uint((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32);
    let al = |c: &Rgba| Value::Number((c.a as f64 / 255.0 * 100.0).round() / 100.0);
    let q = |p: u8| Value::Int(p as i32);
    let deg = |a: f32| Value::Number((a as f64).to_degrees());
    let kind = |inner: bool, top: bool| Value::from(if top { "full" } else if inner { "inner" } else { "outer" });
    match f {
        Filter::Blur { blur_x, blur_y, passes } => cx.make("BlurFilter", &[n(*blur_x), n(*blur_y), q(*passes)]),
        Filter::DropShadow { color, blur_x, blur_y, angle, distance, strength, inner, knockout, composite_source, passes } => cx.make(
            "DropShadowFilter",
            &[
                n(*distance),
                deg(*angle),
                rgb(color),
                al(color),
                n(*blur_x),
                n(*blur_y),
                n(*strength),
                q(*passes),
                (*inner).into(),
                (*knockout).into(),
                (!*composite_source).into(),
            ],
        ),
        Filter::Glow { color, blur_x, blur_y, strength, inner, knockout, passes, .. } => cx.make(
            "GlowFilter",
            &[rgb(color), al(color), n(*blur_x), n(*blur_y), n(*strength), q(*passes), (*inner).into(), (*knockout).into()],
        ),
        Filter::ColorMatrix { matrix } => {
            let a = cx.avm.new_array(matrix.iter().map(|v| n(*v)).collect());
            cx.make("ColorMatrixFilter", &[a])
        }
        Filter::Bevel { shadow, highlight, blur_x, blur_y, angle, distance, strength, inner, knockout, on_top, passes, .. } => cx.make(
            "BevelFilter",
            &[
                n(*distance),
                deg(*angle),
                rgb(highlight),
                al(highlight),
                rgb(shadow),
                al(shadow),
                n(*blur_x),
                n(*blur_y),
                n(*strength),
                q(*passes),
                kind(*inner, *on_top),
                (*knockout).into(),
            ],
        ),
        Filter::GradientGlow { stops, blur_x, blur_y, angle, distance, strength, inner, knockout, on_top, passes, .. }
        | Filter::GradientBevel { stops, blur_x, blur_y, angle, distance, strength, inner, knockout, on_top, passes, .. } => {
            let c = cx.avm.new_array(stops.iter().map(|s| rgb(&s.1)).collect());
            let a = cx.avm.new_array(stops.iter().map(|s| al(&s.1)).collect());
            let r = cx.avm.new_array(stops.iter().map(|s| Value::Int(s.0 as i32)).collect());
            let class = if matches!(f, Filter::GradientGlow { .. }) { "GradientGlowFilter" } else { "GradientBevelFilter" };
            let args = [
                n(*distance),
                deg(*angle),
                c,
                a,
                r,
                n(*blur_x),
                n(*blur_y),
                n(*strength),
                q(*passes),
                kind(*inner, *on_top),
                (*knockout).into(),
            ];
            cx.make(class, &args)
        }
        Filter::Convolution { matrix_x, matrix_y, divisor, bias, matrix, default_color, clamp, preserve_alpha } => {
            let m = cx.avm.new_array(matrix.iter().map(|v| n(*v)).collect());
            let args = [
                q(*matrix_x),
                q(*matrix_y),
                m,
                n(*divisor),
                n(*bias),
                (*preserve_alpha).into(),
                (*clamp).into(),
                rgb(default_color),
                al(default_color),
            ];
            cx.make("ConvolutionFilter", &args)
        }
    }
}

/// A copy with the same fields.
fn clone(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let c = cx.avm.class_of(t);
    let c = native_class(cx, c);
    let o = cx.allocate(c)?;
    for i in 0..cx.avm.class(c).slots.len() {
        let v = cx.slot(t, i);
        cx.set_slot(&o, i, v);
    }
    Ok(o)
}

fn copy_from(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let Some(v @ Value::Obj(_)) = a.first() else {
        return Err(cx.null_error(&Value::Null));
    };
    let c = cx.avm.class_of(t);
    let c = native_class(cx, c);
    for i in 0..cx.avm.class(c).slots.len() {
        let x = cx.slot(v, i);
        cx.set_slot(t, i, x);
    }
    U
}

fn cxform_obj(cx: &mut Cx, c: &ColorTransform) -> Res<Value> {
    let v: [f64; 8] = std::array::from_fn(|i| if i < 4 { c.mult[i] as f64 } else { c.add[i - 4] as f64 });
    values(cx, "ColorTransform", &v)
}

fn target(cx: &mut Cx, t: &Value) -> Res<crate::display::NodeId> {
    let of = cx.slot(t, 0);
    match node_of(cx, &of) {
        Some(n) => Ok(n),
        None => Err(cx.null_error(&Value::Null)),
    }
}

pub const PACK: Pack = Pack {
    decls: "",
    fns: &[
        // Point.
        ("Point", fill),
        ("Point.length", |cx, t, _| {
            let [x, y] = get(cx, t);
            Ok((x * x + y * y).sqrt().into())
        }),
        ("Point.toString", |cx, t, _| {
            let [x, y] = get(cx, t);
            Ok(format!("(x={}, y={})", ns(x), ns(y)).into())
        }),
        ("Point.add", |cx, t, a| {
            let ([x, y], [p, q]) = (get(cx, t), arg(cx, a, 0)?);
            point(cx, x + p, y + q)
        }),
        ("Point.subtract", |cx, t, a| {
            let ([x, y], [p, q]) = (get(cx, t), arg(cx, a, 0)?);
            point(cx, x - p, y - q)
        }),
        ("Point.clone", clone),
        ("Point.copyFrom", copy_from),
        ("Point.equals", |cx, t, a| {
            let (p, q): ([f64; 2], [f64; 2]) = (get(cx, t), arg(cx, a, 0)?);
            Ok((p == q).into())
        }),
        ("Point.normalize", |cx, t, a| {
            let [x, y] = get(cx, t);
            let n = cx.num(a, 0, 0.0)?;
            let l = (x * x + y * y).sqrt();
            if l > 0.0 {
                set(cx, t, &[x * n / l, y * n / l]);
            }
            U
        }),
        ("Point.offset", |cx, t, a| {
            let [x, y] = get(cx, t);
            let (p, q) = (cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            set(cx, t, &[x + p, y + q]);
            U
        }),
        ("Point.setTo", |cx, t, a| {
            let v = nums(cx, a, &[0.0; 2])?;
            set(cx, t, &v);
            U
        }),
        ("Point.distance", |cx, _, a| {
            let ([x, y], [p, q]) = (arg(cx, a, 0)?, arg(cx, a, 1)?);
            Ok((x - p).hypot(y - q).into())
        }),
        ("Point.interpolate", |cx, _, a| {
            let ([x, y], [p, q]) = (arg(cx, a, 0)?, arg(cx, a, 1)?);
            let f = cx.num(a, 2, 0.0)?;
            point(cx, p + (x - p) * f, q + (y - q) * f)
        }),
        ("Point.polar", |cx, _, a| {
            let (l, r) = (cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            point(cx, l * r.cos(), l * r.sin())
        }),
        // Rectangle.
        ("Rectangle", fill),
        ("Rectangle.left", |cx, t, _| Ok(cx.slot(t, 0))),
        ("Rectangle.left=", |cx, t, a| {
            let (r, v): ([f64; 4], _) = (get(cx, t), cx.num(a, 0, 0.0)?);
            set(cx, t, &[v, r[1], r[2] + r[0] - v, r[3]]);
            U
        }),
        ("Rectangle.top", |cx, t, _| Ok(cx.slot(t, 1))),
        ("Rectangle.top=", |cx, t, a| {
            let (r, v): ([f64; 4], _) = (get(cx, t), cx.num(a, 0, 0.0)?);
            set(cx, t, &[r[0], v, r[2], r[3] + r[1] - v]);
            U
        }),
        ("Rectangle.right", |cx, t, _| Ok((cx.slot_num(t, 0) + cx.slot_num(t, 2)).into())),
        ("Rectangle.right=", |cx, t, a| {
            let v = cx.num(a, 0, 0.0)? - cx.slot_num(t, 0);
            cx.set_slot(t, 2, v.into());
            U
        }),
        ("Rectangle.bottom", |cx, t, _| Ok((cx.slot_num(t, 1) + cx.slot_num(t, 3)).into())),
        ("Rectangle.bottom=", |cx, t, a| {
            let v = cx.num(a, 0, 0.0)? - cx.slot_num(t, 1);
            cx.set_slot(t, 3, v.into());
            U
        }),
        ("Rectangle.topLeft", |cx, t, _| {
            let r: [f64; 4] = get(cx, t);
            point(cx, r[0], r[1])
        }),
        ("Rectangle.topLeft=", |cx, t, a| {
            let (r, [x, y]): ([f64; 4], _) = (get(cx, t), arg(cx, a, 0)?);
            set(cx, t, &[x, y, r[2] + r[0] - x, r[3] + r[1] - y]);
            U
        }),
        ("Rectangle.bottomRight", |cx, t, _| {
            let r: [f64; 4] = get(cx, t);
            point(cx, r[0] + r[2], r[1] + r[3])
        }),
        ("Rectangle.bottomRight=", |cx, t, a| {
            let (r, [x, y]): ([f64; 4], _) = (get(cx, t), arg(cx, a, 0)?);
            set(cx, t, &[r[0], r[1], x - r[0], y - r[1]]);
            U
        }),
        ("Rectangle.size", |cx, t, _| {
            let r: [f64; 4] = get(cx, t);
            point(cx, r[2], r[3])
        }),
        ("Rectangle.size=", |cx, t, a| {
            let (r, [x, y]): ([f64; 4], _) = (get(cx, t), arg(cx, a, 0)?);
            set(cx, t, &[r[0], r[1], x, y]);
            U
        }),
        ("Rectangle.clone", clone),
        ("Rectangle.copyFrom", copy_from),
        ("Rectangle.isEmpty", |cx, t, _| Ok(rect_empty(&get(cx, t)).into())),
        ("Rectangle.setEmpty", |cx, t, _| {
            set(cx, t, &[0.0; 4]);
            U
        }),
        ("Rectangle.setTo", |cx, t, a| {
            let v = nums(cx, a, &[0.0; 4])?;
            set(cx, t, &v);
            U
        }),
        ("Rectangle.inflate", |cx, t, a| {
            let (r, dx, dy): ([f64; 4], _, _) = (get(cx, t), cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            set(cx, t, &[r[0] - dx, r[1] - dy, r[2] + 2.0 * dx, r[3] + 2.0 * dy]);
            U
        }),
        ("Rectangle.inflatePoint", |cx, t, a| {
            let (r, [dx, dy]): ([f64; 4], _) = (get(cx, t), arg(cx, a, 0)?);
            set(cx, t, &[r[0] - dx, r[1] - dy, r[2] + 2.0 * dx, r[3] + 2.0 * dy]);
            U
        }),
        ("Rectangle.offset", |cx, t, a| {
            let (r, dx, dy): ([f64; 4], _, _) = (get(cx, t), cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            set(cx, t, &[r[0] + dx, r[1] + dy]);
            U
        }),
        ("Rectangle.offsetPoint", |cx, t, a| {
            let (r, [dx, dy]): ([f64; 4], _) = (get(cx, t), arg(cx, a, 0)?);
            set(cx, t, &[r[0] + dx, r[1] + dy]);
            U
        }),
        ("Rectangle.contains", |cx, t, a| {
            let (e, x, y) = (edges(&get(cx, t)), cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            Ok((x >= e[0] && y >= e[1] && x < e[2] && y < e[3]).into())
        }),
        ("Rectangle.containsPoint", |cx, t, a| {
            let (e, [x, y]) = (edges(&get(cx, t)), arg(cx, a, 0)?);
            Ok((x >= e[0] && y >= e[1] && x < e[2] && y < e[3]).into())
        }),
        ("Rectangle.containsRect", |cx, t, a| {
            let (e, o) = (edges(&get(cx, t)), arg(cx, a, 0)?);
            let f = edges(&o);
            let i = f[0] >= e[0] && f[1] >= e[1] && f[2] <= e[2] && f[3] <= e[3];
            Ok((i && (o[2] > 0.0 && o[3] > 0.0)).into())
        }),
        ("Rectangle.intersection", |cx, t, a| {
            let r = intersect(&get(cx, t), &arg(cx, a, 0)?);
            values(cx, "Rectangle", &r)
        }),
        ("Rectangle.intersects", |cx, t, a| {
            let r = intersect(&get(cx, t), &arg(cx, a, 0)?);
            Ok((!rect_empty(&r)).into())
        }),
        ("Rectangle.union", |cx, t, a| {
            let (p, q): ([f64; 4], [f64; 4]) = (get(cx, t), arg(cx, a, 0)?);
            let r = if rect_empty(&p) {
                q
            } else if rect_empty(&q) {
                p
            } else {
                let (a, b) = (edges(&p), edges(&q));
                let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
                [x, y, a[2].max(b[2]) - x, a[3].max(b[3]) - y]
            };
            values(cx, "Rectangle", &r)
        }),
        ("Rectangle.equals", |cx, t, a| {
            let (p, q): ([f64; 4], [f64; 4]) = (get(cx, t), arg(cx, a, 0)?);
            Ok((p == q).into())
        }),
        ("Rectangle.toString", |cx, t, _| {
            let r: [f64; 4] = get(cx, t);
            Ok(format!("(x={}, y={}, w={}, h={})", ns(r[0]), ns(r[1]), ns(r[2]), ns(r[3])).into())
        }),
        // Matrix.
        ("Matrix", fill),
        ("Matrix.clone", clone),
        ("Matrix.copyFrom", copy_from),
        ("Matrix.concat", |cx, t, a| {
            let m = mat_mul(&get(cx, t), &arg(cx, a, 0)?);
            set(cx, t, &m);
            U
        }),
        ("Matrix.identity", |cx, t, _| {
            set(cx, t, &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            U
        }),
        ("Matrix.invert", |cx, t, _| {
            let m = mat_invert(&get(cx, t));
            set(cx, t, &m);
            U
        }),
        ("Matrix.rotate", |cx, t, a| {
            let (s, c) = cx.num(a, 0, 0.0)?.sin_cos();
            let m = mat_mul(&get(cx, t), &[c, s, -s, c, 0.0, 0.0]);
            set(cx, t, &m);
            U
        }),
        ("Matrix.scale", |cx, t, a| {
            let (x, y) = (cx.num(a, 0, 1.0)?, cx.num(a, 1, 1.0)?);
            let m: [f64; 6] = get(cx, t);
            set(cx, t, &[m[0] * x, m[1] * y, m[2] * x, m[3] * y, m[4] * x, m[5] * y]);
            U
        }),
        ("Matrix.translate", |cx, t, a| {
            let (x, y) = (cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            let m: [f64; 6] = get(cx, t);
            cx.set_slot(t, 4, (m[4] + x).into());
            cx.set_slot(t, 5, (m[5] + y).into());
            U
        }),
        ("Matrix.setTo", |cx, t, a| {
            let v = nums(cx, a, &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0])?;
            set(cx, t, &v);
            U
        }),
        ("Matrix.createBox", |cx, t, a| {
            let v = nums(cx, a, &[1.0, 1.0, 0.0, 0.0, 0.0])?;
            set(cx, t, &create_box(v[0], v[1], v[2], v[3], v[4]));
            U
        }),
        ("Matrix.createGradientBox", |cx, t, a| {
            let v = nums(cx, a, &[0.0; 5])?;
            let m = create_box(v[0] / 1638.4, v[1] / 1638.4, v[2], v[3] + v[0] / 2.0, v[4] + v[1] / 2.0);
            set(cx, t, &m);
            U
        }),
        ("Matrix.transformPoint", |cx, t, a| {
            let [x, y] = arg(cx, a, 0)?;
            let (x, y) = apply(&get(cx, t), x, y);
            point(cx, x, y)
        }),
        ("Matrix.deltaTransformPoint", |cx, t, a| {
            let [x, y] = arg(cx, a, 0)?;
            let mut m: [f64; 6] = get(cx, t);
            (m[4], m[5]) = (0.0, 0.0);
            let (x, y) = apply(&m, x, y);
            point(cx, x, y)
        }),
        ("Matrix.toString", |cx, t, _| {
            let m: [f64; 6] = get(cx, t);
            let s = format!("(a={}, b={}, c={}, d={}, tx={}, ty={})", ns(m[0]), ns(m[1]), ns(m[2]), ns(m[3]), ns(m[4]), ns(m[5]));
            Ok(s.into())
        }),
        // ColorTransform.
        ("ColorTransform", fill),
        ("ColorTransform.color", |cx, t, _| {
            let c: [f64; 8] = get(cx, t);
            let b = |v: f64| (v as i32 & 0xff) as u32;
            Ok(Value::Uint(b(c[4]) << 16 | b(c[5]) << 8 | b(c[6])))
        }),
        ("ColorTransform.color=", |cx, t, a| {
            let v = cx.uint(a, 0, 0)?;
            for i in 0..3 {
                cx.set_slot(t, i, 0.0.into());
                cx.set_slot(t, i + 4, ((v >> (16 - 8 * i) & 0xff) as f64).into());
            }
            U
        }),
        ("ColorTransform.concat", |cx, t, a| {
            let (p, q): ([f64; 8], [f64; 8]) = (get(cx, t), arg(cx, a, 0)?);
            let r: [f64; 8] = std::array::from_fn(|i| if i < 4 { p[i] * q[i] } else { p[i] + p[i - 4] * q[i] });
            set(cx, t, &r);
            U
        }),
        ("ColorTransform.toString", |cx, t, _| {
            let c: [f64; 8] = get(cx, t);
            let n = ["redMultiplier", "greenMultiplier", "blueMultiplier", "alphaMultiplier", "redOffset", "greenOffset", "blueOffset", "alphaOffset"];
            let l: Vec<String> = n.iter().zip(c).map(|(n, v)| format!("{n}={}", ns(v))).collect();
            Ok(format!("({})", l.join(", ")).into())
        }),
        // Transform.
        ("PerspectiveProjection", |cx, t, _| {
            let (w, h) = Avm1Host::stage_size(pl(cx));
            let center = point(cx, w / 2., h / 2.)?;
            cx.set_slot(t, 0, 55.0.into());
            cx.set_slot(t, 1, (w / 2. / 27.5_f64.to_radians().tan()).into());
            cx.set_slot(t, 2, center);
            U
        }),
        ("Transform.perspectiveProjection", |cx, t, _| {
            let id = target(cx, t)?;
            let p = pl(cx);
            if let Some(o) = p.a3(id).and_then(|a| a.projection) {
                return Ok(o.into());
            }
            if p.root_of(id) != Some(id) {
                return Ok(Value::Null);
            }
            let v = cx.make("PerspectiveProjection", &[])?;
            if let Some(a) = pl(cx).a3m(id) {
                a.projection = v.obj();
            }
            Ok(v)
        }),
        ("Transform.perspectiveProjection=", |cx, t, args| {
            let id = target(cx, t)?;
            if let Some(a) = pl(cx).a3m(id) {
                a.projection = args.first().and_then(Value::obj);
            }
            U
        }),
        ("Transform.matrix", |cx, t, _| {
            let id = target(cx, t)?;
            let m = Avm1Host::matrix(pl(cx), pack(id), false);
            matrix(cx, m)
        }),
        ("Transform.matrix=", |cx, t, a| {
            let id = target(cx, t)?;
            if let Some(mut m) = a.first().and_then(|v| read_matrix(cx, v)) {
                for v in &mut m[4..] {
                    *v = (*v * 20.0) as i32 as f64 / 20.0;
                }
                Avm1Host::set_matrix(pl(cx), pack(id), m);
            }
            U
        }),
        ("Transform.concatenatedMatrix", |cx, t, _| {
            let id = target(cx, t)?;
            let m = Avm1Host::matrix(pl(cx), pack(id), true);
            matrix(cx, m)
        }),
        ("Transform.colorTransform", |cx, t, _| {
            let id = target(cx, t)?;
            let c = pl(cx).tree.get(id).map(|n| n.cxform).unwrap_or_default();
            cxform_obj(cx, &c)
        }),
        ("Transform.colorTransform=", |cx, t, a| {
            let id = target(cx, t)?;
            if let Some(c) = a.first().and_then(|v| read_cxform(cx, v)) {
                Avm1Host::set_color_transform(pl(cx), pack(id), c);
            }
            U
        }),
        ("Transform.concatenatedColorTransform", |cx, t, _| {
            let id = target(cx, t)?;
            let mut c = ColorTransform::IDENTITY;
            let mut cur = Some(id);
            while let Some(n) = cur.and_then(|i| pl(cx).tree.get(i)) {
                c = n.cxform.mul(&c);
                cur = n.parent;
            }
            cxform_obj(cx, &c)
        }),
        ("Transform.pixelBounds", |cx, t, _| {
            let id = target(cx, t)?;
            let p = pl(cx);
            let b = p.local_bounds(id).transform(&p.world_matrix(id));
            let q = |v: f32| v as f64 / 20.0;
            if b.is_empty() {
                return rect(cx, 0.0, 0.0, 0.0, 0.0);
            }
            rect(cx, q(b.x0).floor(), q(b.y0).floor(), q(b.x1 - b.x0).ceil(), q(b.y1 - b.y0).ceil())
        }),
        ("Transform.matrix3D", |_, _, _| Ok(Value::Null)),
        ("Transform.matrix3D=", |_, _, _| U),
        // Vector3D.
        ("Vector3D", fill),
        ("Vector3D.length", |cx, t, _| {
            let [x, y, z] = get(cx, t);
            Ok((x * x + y * y + z * z).sqrt().into())
        }),
        ("Vector3D.lengthSquared", |cx, t, _| {
            let [x, y, z] = get(cx, t);
            Ok((x * x + y * y + z * z).into())
        }),
        ("Vector3D.add", |cx, t, a| {
            let (p, q): ([f64; 3], [f64; 3]) = (get(cx, t), arg(cx, a, 0)?);
            values(cx, "Vector3D", &[p[0] + q[0], p[1] + q[1], p[2] + q[2]])
        }),
        ("Vector3D.subtract", |cx, t, a| {
            let (p, q): ([f64; 3], [f64; 3]) = (get(cx, t), arg(cx, a, 0)?);
            values(cx, "Vector3D", &[p[0] - q[0], p[1] - q[1], p[2] - q[2]])
        }),
        ("Vector3D.incrementBy", |cx, t, a| {
            let (p, q): ([f64; 3], [f64; 3]) = (get(cx, t), arg(cx, a, 0)?);
            set(cx, t, &[p[0] + q[0], p[1] + q[1], p[2] + q[2]]);
            U
        }),
        ("Vector3D.decrementBy", |cx, t, a| {
            let (p, q): ([f64; 3], [f64; 3]) = (get(cx, t), arg(cx, a, 0)?);
            set(cx, t, &[p[0] - q[0], p[1] - q[1], p[2] - q[2]]);
            U
        }),
        ("Vector3D.scaleBy", |cx, t, a| {
            let (p, s): ([f64; 3], _) = (get(cx, t), cx.num(a, 0, 1.0)?);
            set(cx, t, &[p[0] * s, p[1] * s, p[2] * s]);
            U
        }),
        ("Vector3D.negate", |cx, t, _| {
            let p: [f64; 3] = get(cx, t);
            set(cx, t, &[-p[0], -p[1], -p[2]]);
            U
        }),
        ("Vector3D.project", |cx, t, _| {
            let p: [f64; 4] = get(cx, t);
            set(cx, t, &[p[0] / p[3], p[1] / p[3], p[2] / p[3]]);
            U
        }),
        ("Vector3D.normalize", |cx, t, _| {
            let [x, y, z] = get(cx, t);
            let l: f64 = (x * x + y * y + z * z).sqrt();
            if l > 0.0 {
                set(cx, t, &[x / l, y / l, z / l]);
            }
            Ok(l.into())
        }),
        ("Vector3D.dotProduct", |cx, t, a| {
            let (p, q): ([f64; 3], [f64; 3]) = (get(cx, t), arg(cx, a, 0)?);
            Ok((p[0] * q[0] + p[1] * q[1] + p[2] * q[2]).into())
        }),
        ("Vector3D.crossProduct", |cx, t, a| {
            let (p, q): ([f64; 3], [f64; 3]) = (get(cx, t), arg(cx, a, 0)?);
            let r = [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0], 1.0];
            values(cx, "Vector3D", &r)
        }),
        ("Vector3D.clone", clone),
        ("Vector3D.copyFrom", |cx, t, a| {
            let q: [f64; 3] = arg(cx, a, 0)?;
            set(cx, t, &q);
            U
        }),
        ("Vector3D.setTo", |cx, t, a| {
            let v = nums(cx, a, &[0.0; 3])?;
            set(cx, t, &v);
            U
        }),
        ("Vector3D.equals", |cx, t, a| {
            let (p, q): ([f64; 4], [f64; 4]) = (get(cx, t), arg(cx, a, 0)?);
            Ok((p[..3] == q[..3] && (!cx.boolean(a, 1, false) || p[3] == q[3])).into())
        }),
        ("Vector3D.toString", |cx, t, _| {
            let p: [f64; 3] = get(cx, t);
            Ok(format!("Vector3D({}, {}, {})", ns(p[0]), ns(p[1]), ns(p[2])).into())
        }),
        ("Vector3D.distance", |cx, _, a| {
            let (p, q): ([f64; 3], [f64; 3]) = (arg(cx, a, 0)?, arg(cx, a, 1)?);
            Ok(((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt().into())
        }),
        // Filters.
        ("BitmapFilter.clone", clone),
        ("BevelFilter", fill),
        ("BlurFilter", fill),
        ("ColorMatrixFilter", fill),
        ("ConvolutionFilter", fill),
        ("DisplacementMapFilter", fill),
        ("DropShadowFilter", fill),
        ("GlowFilter", fill),
        ("GradientBevelFilter", fill),
        ("GradientGlowFilter", fill),
        ("ShaderFilter", fill),
        // Other plain holders of their arguments.
        ("FrameLabel", fill),
        ("Scene", fill),
        ("GraphicsBitmapFill", fill),
        ("GraphicsGradientFill", fill),
        ("GraphicsPath", fill),
        ("GraphicsSolidFill", fill),
        ("GraphicsStroke", fill),
    ],
    allocs: &[],
};

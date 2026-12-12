//! flash.display.Graphics on the drawing API's shape builder.

use flint_avm2::builtins::array::items;
use flint_avm2::{Cx, NativeData, Pack, Res, Value};
use flint_swf::{FillStyle, LineStyle};

use super::{bitmap, geom, node_of, pl};
use crate::drawing::{self, Drawing};

const U: Res<Value> = Ok(Value::Undefined);

fn tw(v: f64) -> i32 {
    (v * 20.0) as i32
}

/// Changes the shape a Graphics object draws on.
fn draw(cx: &mut Cx, t: &Value, f: impl FnOnce(&mut Drawing)) -> Res<Value> {
    let of = cx.slot(t, 0);
    if let Some(id) = node_of(cx, &of) {
        let p = pl(cx);
        if let Some(d) = p.drawing_mut(id) {
            d.swf = bitmap::SCRIPT_SWF;
            f(d);
        }
        p.tree.mark_dirty(id);
    }
    U
}

fn gradient(cx: &mut Cx, a: &[Value]) -> Res<FillStyle> {
    let list = |cx: &Cx, i: usize| -> Vec<f64> { a.get(i).map(|v| items(cx, v).iter().map(|v| v.prim_number()).collect()).unwrap_or_default() };
    let radial = cx.string(a, 0, "linear")?.eq_str("radial");
    let colors: Vec<u32> = list(cx, 1).into_iter().map(flint_avm2::value::to_u32).collect();
    let alphas: Vec<f64> = list(cx, 2).into_iter().map(|a| a * 100.0).collect();
    let ratios = list(cx, 3);
    let m = a.get(4).and_then(|v| geom::read_matrix(cx, v)).unwrap_or([100.0 / 1638.4, 0.0, 0.0, 100.0 / 1638.4, 0.0, 0.0]);
    let spread = cx.opt_str(a, 5)?.map_or("pad".to_string(), |s| s.to_string());
    let interp = cx.opt_str(a, 6)?.map_or("rgb".to_string(), |s| s.to_string());
    let focal = cx.num(a, 7, 0.0)?;
    Ok(drawing::gradient(radial, &colors, &alphas, &ratios, m, &spread, &interp, focal))
}

fn bitmap_fill(cx: &mut Cx, a: &[Value]) -> Res<Option<FillStyle>> {
    let Some(id) = a.first().and_then(|v| bitmap::id_of(cx, v)) else {
        return Ok(None);
    };
    let m = a.get(1).and_then(|v| geom::read_matrix(cx, v)).unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let matrix = flint_swf::Matrix {
        a: (m[0] * 20.0) as f32,
        b: (m[1] * 20.0) as f32,
        c: (m[2] * 20.0) as f32,
        d: (m[3] * 20.0) as f32,
        tx: tw(m[4]),
        ty: tw(m[5]),
    };
    Ok(Some(FillStyle::Bitmap { id: id as u16, matrix, repeating: cx.boolean(a, 2, true), smoothed: cx.boolean(a, 3, false) }))
}

fn line_style(cx: &mut Cx, a: &[Value]) -> Res<Option<LineStyle>> {
    use flint_swf::tags::shape::*;
    let w = cx.num(a, 0, f64::NAN)?;
    if w.is_nan() {
        return Ok(None);
    }
    let color = cx.uint(a, 1, 0)?;
    let alpha = cx.num(a, 2, 1.0)?;
    let hint = cx.boolean(a, 3, false);
    let mode = cx.opt_str(a, 4)?.map(|s| s.to_string()).unwrap_or_default();
    let caps = cx.opt_str(a, 5)?.map(|s| s.to_string()).unwrap_or_default();
    let joints = cx.opt_str(a, 6)?.map(|s| s.to_string()).unwrap_or_default();
    let miter = cx.num(a, 7, 3.0)?;
    let cap = match caps.as_str() {
        "none" => 1,
        "square" => 2,
        _ => 0,
    };
    let join = match joints.as_str() {
        "bevel" => 1,
        "miter" => 2,
        _ => 0,
    };
    let mut flags = match mode.as_str() {
        "none" => LINE_NO_HSCALE | LINE_NO_VSCALE,
        "horizontal" => LINE_NO_HSCALE,
        "vertical" => LINE_NO_VSCALE,
        _ => 0,
    };
    if hint {
        flags |= LINE_PIXEL_HINTING;
    }
    Ok(Some(LineStyle {
        width: (w.clamp(0.0, 255.0) * 20.0) as u16,
        color: drawing::rgba(color, alpha * 100.0),
        start_cap: cap,
        end_cap: cap,
        join,
        miter: (join == 2).then(|| miter.clamp(1.0, 255.0) as f32),
        fill: None,
        flags,
    }))
}

/// An elliptical quarter from one axis end to the next, as two curves.
fn quarter(d: &mut Drawing, cx: f64, cy: f64, rx: f64, ry: f64, from: f64) {
    let step = std::f64::consts::FRAC_PI_4;
    let k = (step / 2.0).cos();
    for i in 0..2 {
        let a = from + step * i as f64;
        let (m, e) = (a + step / 2.0, a + step);
        d.curve_to(
            tw(cx + rx * m.cos() / k),
            tw(cy + ry * m.sin() / k),
            tw(cx + rx * e.cos()),
            tw(cy + ry * e.sin()),
        );
    }
}

fn ellipse(d: &mut Drawing, cx: f64, cy: f64, rx: f64, ry: f64) {
    d.move_to(tw(cx + rx), tw(cy));
    for i in 0..4 {
        quarter(d, cx, cy, rx, ry, std::f64::consts::FRAC_PI_2 * i as f64);
    }
}

/// Corner radii in the order top left, top right, bottom right, bottom
/// left, each (x, y).
fn round_rect(d: &mut Drawing, x: f64, y: f64, w: f64, h: f64, r: [(f64, f64); 4]) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (x1, y1) = (x + w, y + h);
    d.move_to(tw(x1), tw(y1 - r[2].1));
    quarter(d, x1 - r[2].0, y1 - r[2].1, r[2].0, r[2].1, 0.0);
    d.line_to(tw(x + r[3].0), tw(y1));
    quarter(d, x + r[3].0, y1 - r[3].1, r[3].0, r[3].1, FRAC_PI_2);
    d.line_to(tw(x), tw(y + r[0].1));
    quarter(d, x + r[0].0, y + r[0].1, r[0].0, r[0].1, PI);
    d.line_to(tw(x1 - r[1].0), tw(y));
    quarter(d, x1 - r[1].0, y + r[1].1, r[1].0, r[1].1, PI + FRAC_PI_2);
    d.line_to(tw(x1), tw(y1 - r[2].1));
}

fn cubic(d: &mut Drawing, p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64)) {
    // Four quadratics along the curve, each through its tangents.
    let at = |t: f64| {
        let u = 1.0 - t;
        let f = |a: f64, b: f64, c: f64, d: f64| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
        let g = |a: f64, b: f64, c: f64, d: f64| 3.0 * u * u * (b - a) + 6.0 * u * t * (c - b) + 3.0 * t * t * (d - c);
        ((f(p0.0, p1.0, p2.0, p3.0), f(p0.1, p1.1, p2.1, p3.1)), (g(p0.0, p1.0, p2.0, p3.0), g(p0.1, p1.1, p2.1, p3.1)))
    };
    const N: usize = 4;
    let mut a = at(0.0);
    for i in 1..=N {
        let b = at(i as f64 / N as f64);
        let h = 1.0 / N as f64 / 4.0;
        // The mean of where the two ends' tangents point.
        let c = (
            (a.0.0 + b.0.0) / 2.0 + (a.1.0 - b.1.0) * h,
            (a.0.1 + b.0.1) / 2.0 + (a.1.1 - b.1.1) * h,
        );
        d.curve_to(tw(c.0), tw(c.1), tw(b.0.0), tw(b.0.1));
        a = b;
    }
}

fn four(cx: &mut Cx, a: &[Value], i: usize) -> Res<[f64; 4]> {
    Ok([cx.num(a, i, 0.0)?, cx.num(a, i + 1, 0.0)?, cx.num(a, i + 2, 0.0)?, cx.num(a, i + 3, 0.0)?])
}

fn numbers(cx: &Cx, v: Option<&Value>) -> Vec<f64> {
    let Some(Value::Obj(o)) = v else {
        return Vec::new();
    };
    match &cx.avm.heap.get(*o).native {
        NativeData::VecNumber(v) => v.v.clone(),
        NativeData::VecInt(v) => v.v.iter().map(|v| *v as f64).collect(),
        NativeData::VecUint(v) => v.v.iter().map(|v| *v as f64).collect(),
        NativeData::Array(v) => v.iter().map(|v| v.prim_number()).collect(),
        _ => Vec::new(),
    }
}

fn path(d: &mut Drawing, cmds: &[f64], data: &[f64]) {
    let mut i = 0;
    let mut pen = (0.0, 0.0);
    for c in cmds {
        let n = match *c as i32 {
            1 | 2 => 2,
            3 | 4 | 5 => 4,
            6 => 6,
            _ => continue,
        };
        let Some(v) = data.get(i..i + n) else {
            return;
        };
        i += n;
        match *c as i32 {
            1 => d.move_to(tw(v[0]), tw(v[1])),
            2 => d.line_to(tw(v[0]), tw(v[1])),
            3 => d.curve_to(tw(v[0]), tw(v[1]), tw(v[2]), tw(v[3])),
            4 => d.move_to(tw(v[2]), tw(v[3])),
            5 => d.line_to(tw(v[2]), tw(v[3])),
            _ => cubic(d, pen, (v[0], v[1]), (v[2], v[3]), (v[4], v[5])),
        }
        pen = (v[n - 2], v[n - 1]);
    }
}

pub const PACK: Pack = Pack {
    decls: "",
    fns: &[
        ("Graphics.clear", |cx, t, _| draw(cx, t, |d| d.clear())),
        ("Graphics.beginFill", |cx, t, a| {
            let (c, al) = (cx.uint(a, 0, 0)?, cx.num(a, 1, 1.0)?);
            draw(cx, t, |d| d.begin_fill(drawing::solid(c, al * 100.0)))
        }),
        ("Graphics.beginGradientFill", |cx, t, a| {
            let f = gradient(cx, a)?;
            draw(cx, t, |d| d.begin_fill(f))
        }),
        ("Graphics.beginBitmapFill", |cx, t, a| {
            let f = bitmap_fill(cx, a)?;
            draw(cx, t, |d| d.begin_fill(f.unwrap_or(drawing::solid(0, 0.0))))
        }),
        ("Graphics.endFill", |cx, t, _| draw(cx, t, |d| d.end_fill())),
        ("Graphics.lineStyle", |cx, t, a| {
            let s = line_style(cx, a)?;
            draw(cx, t, |d| d.line_style(s))
        }),
        ("Graphics.lineGradientStyle", |cx, t, a| {
            let f = gradient(cx, a)?;
            draw(cx, t, |d| d.line_fill(f))
        }),
        ("Graphics.lineBitmapStyle", |cx, t, a| {
            let f = bitmap_fill(cx, a)?;
            draw(cx, t, |d| {
                if let Some(f) = f {
                    d.line_fill(f)
                }
            })
        }),
        ("Graphics.moveTo", |cx, t, a| {
            let (x, y) = (cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            draw(cx, t, |d| d.move_to(tw(x), tw(y)))
        }),
        ("Graphics.lineTo", |cx, t, a| {
            let (x, y) = (cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            draw(cx, t, |d| d.line_to(tw(x), tw(y)))
        }),
        ("Graphics.curveTo", |cx, t, a| {
            let v = four(cx, a, 0)?;
            draw(cx, t, |d| d.curve_to(tw(v[0]), tw(v[1]), tw(v[2]), tw(v[3])))
        }),
        ("Graphics.cubicCurveTo", |cx, t, a| {
            let v = four(cx, a, 0)?;
            let e = (cx.num(a, 4, 0.0)?, cx.num(a, 5, 0.0)?);
            draw(cx, t, |d| {
                let (x, y) = d.pen();
                cubic(d, (x as f64 / 20.0, y as f64 / 20.0), (v[0], v[1]), (v[2], v[3]), e)
            })
        }),
        ("Graphics.drawRect", |cx, t, a| {
            let [x, y, w, h] = four(cx, a, 0)?;
            draw(cx, t, |d| {
                d.move_to(tw(x), tw(y));
                d.line_to(tw(x + w), tw(y));
                d.line_to(tw(x + w), tw(y + h));
                d.line_to(tw(x), tw(y + h));
                d.line_to(tw(x), tw(y));
            })
        }),
        ("Graphics.drawCircle", |cx, t, a| {
            let (x, y, r) = (cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?, cx.num(a, 2, 0.0)?);
            draw(cx, t, |d| ellipse(d, x, y, r, r))
        }),
        ("Graphics.drawEllipse", |cx, t, a| {
            let [x, y, w, h] = four(cx, a, 0)?;
            draw(cx, t, |d| ellipse(d, x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0))
        }),
        ("Graphics.drawRoundRect", |cx, t, a| {
            let [x, y, w, h] = four(cx, a, 0)?;
            let ew = cx.num(a, 4, 0.0)?;
            let eh = cx.num(a, 5, f64::NAN)?;
            let eh = if eh.is_nan() { ew } else { eh };
            let r = ((ew.min(w) / 2.0).max(0.0), (eh.min(h) / 2.0).max(0.0));
            draw(cx, t, |d| round_rect(d, x, y, w, h, [r; 4]))
        }),
        ("Graphics.drawRoundRectComplex", |cx, t, a| {
            let [x, y, w, h] = four(cx, a, 0)?;
            let [tl, tr, bl, br] = four(cx, a, 4)?;
            let q = |r: f64| {
                let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
                (r, r)
            };
            draw(cx, t, |d| round_rect(d, x, y, w, h, [q(tl), q(tr), q(br), q(bl)]))
        }),
        ("Graphics.drawPath", |cx, t, a| {
            let (c, v) = (numbers(cx, a.first()), numbers(cx, a.get(1)));
            draw(cx, t, |d| path(d, &c, &v))
        }),
        ("Graphics.drawTriangles", |cx, t, a| {
            let (v, ix) = (numbers(cx, a.first()), numbers(cx, a.get(1)));
            let ix: Vec<usize> = if ix.is_empty() { (0..v.len() / 2).collect() } else { ix.iter().map(|i| *i as usize).collect() };
            draw(cx, t, |d| {
                for q in ix.chunks_exact(3) {
                    let at = |i: usize| Some((tw(*v.get(q[i] * 2)?), tw(*v.get(q[i] * 2 + 1)?)));
                    if let (Some(a), Some(b), Some(c)) = (at(0), at(1), at(2)) {
                        d.move_to(a.0, a.1);
                        d.line_to(b.0, b.1);
                        d.line_to(c.0, c.1);
                        d.line_to(a.0, a.1);
                    }
                }
            })
        }),
        ("Graphics.drawGraphicsData", |cx, t, a| {
            for g in a.first().map(|v| items(cx, v)).unwrap_or_default() {
                let f = |cx: &Cx, i: usize| cx.slot(&g, i);
                if cx.is(&g, "GraphicsSolidFill") {
                    let v = [f(cx, 0), f(cx, 1)];
                    cx.call_public(t, "beginFill", &v)?;
                } else if cx.is(&g, "GraphicsGradientFill") {
                    let v: Vec<Value> = (0..8).map(|i| f(cx, i)).collect();
                    cx.call_public(t, "beginGradientFill", &v)?;
                } else if cx.is(&g, "GraphicsBitmapFill") {
                    let v: Vec<Value> = (0..4).map(|i| f(cx, i)).collect();
                    cx.call_public(t, "beginBitmapFill", &v)?;
                } else if cx.is(&g, "GraphicsPath") {
                    let v = [f(cx, 0), f(cx, 1)];
                    cx.call_public(t, "drawPath", &v)?;
                } else if cx.is(&g, "GraphicsEndFill") {
                    cx.call_public(t, "endFill", &[])?;
                } else if cx.is(&g, "GraphicsStroke") {
                    let s = f(cx, 6);
                    let (c, al) = if cx.is(&s, "GraphicsSolidFill") { (cx.slot(&s, 0), cx.slot(&s, 1)) } else { (0u32.into(), 1.0.into()) };
                    let v = [f(cx, 0), c, al, f(cx, 1), f(cx, 2), f(cx, 3), f(cx, 4), f(cx, 5)];
                    cx.call_public(t, "lineStyle", &v)?;
                }
            }
            U
        }),
        ("Graphics.copyFrom", |cx, t, a| {
            let of = a.first().map(|v| cx.slot(v, 0));
            let src = of.and_then(|v| node_of(cx, &v));
            let d = src.and_then(|s| pl(cx).tree.get(s).and_then(|n| n.script.drawing.clone()));
            draw(cx, t, |x| {
                let v = x.version.wrapping_add(1);
                *x = d.map(|d| *d).unwrap_or_default();
                x.version = v;
                x.swf = bitmap::SCRIPT_SWF;
            })
        }),
    ],
    allocs: &[],
};

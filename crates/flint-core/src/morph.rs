//! Morph shapes: blending the start and end records and styles at a ratio,
//! with a small per-morph cache of recent ratios.

use std::rc::Rc;

use flint_swf::{FillStyle, Gradient, LineStyle, Rgba, ShapeRecord, ShapeStyles};

use crate::geom::Bounds;
use crate::library::{MorphDef, ShapeDef};

/// Ratios kept per morph.
pub const MORPH_CACHE_SIZE: usize = 64;

/// The most recently used ratios first.
#[derive(Debug, Default)]
pub struct MorphCache {
    entries: Vec<(u16, Rc<ShapeDef>)>,
}

impl MorphCache {
    /// The cached shape for `ratio`, moved to the front.
    pub fn get(&mut self, ratio: u16) -> Option<Rc<ShapeDef>> {
        let i = self.entries.iter().position(|(r, _)| *r == ratio)?;
        let e = self.entries.remove(i);
        let s = e.1.clone();
        self.entries.insert(0, e);
        Some(s)
    }

    /// Adds a shape; returns the ratio evicted, if any.
    pub fn put(&mut self, ratio: u16, shape: Rc<ShapeDef>) -> Option<u16> {
        self.entries.insert(0, (ratio, shape));
        if self.entries.len() > MORPH_CACHE_SIZE { self.entries.pop().map(|e| e.0) } else { None }
    }
}

/// The morph's shape at `ratio` (0 start, 65535 end), from the cache when
/// it is there. The second value is a ratio the cache evicted.
pub fn morph_at(def: &MorphDef, ratio: u16) -> (Rc<ShapeDef>, Option<u16>) {
    if let Some(s) = def.cache.borrow_mut().get(ratio) {
        return (s, None);
    }
    let s = Rc::new(build(def, ratio));
    let evicted = def.cache.borrow_mut().put(ratio, s.clone());
    (s, evicted)
}

/// Truncated toward zero, as Ruffle does: rounding puts mid-ratio morphs a
/// twip off the reference.
fn lerp_i(a: i32, b: i32, t: f32) -> i32 {
    (a as f32 + (b - a) as f32 * t) as i32
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

fn lerp_rgba(a: &Rgba, b: &Rgba, t: f32) -> Rgba {
    Rgba { r: lerp_u8(a.r, b.r, t), g: lerp_u8(a.g, b.g, t), b: lerp_u8(a.b, b.b, t), a: lerp_u8(a.a, b.a, t) }
}

fn lerp_matrix(a: &flint_swf::Matrix, b: &flint_swf::Matrix, t: f32) -> flint_swf::Matrix {
    let l = |x: f32, y: f32| x + (y - x) * t;
    flint_swf::Matrix {
        a: l(a.a, b.a),
        b: l(a.b, b.b),
        c: l(a.c, b.c),
        d: l(a.d, b.d),
        tx: lerp_i(a.tx, b.tx, t),
        ty: lerp_i(a.ty, b.ty, t),
    }
}

fn lerp_gradient(a: &Gradient, b: &Gradient, t: f32) -> Gradient {
    let records = a
        .records
        .iter()
        .zip(b.records.iter())
        .map(|((ra, ca), (rb, cb))| (lerp_u8(*ra, *rb, t), lerp_rgba(ca, cb, t)))
        .collect();
    let focal = match (a.focal, b.focal) {
        (Some(x), Some(y)) => Some(x + (y - x) * t),
        (x, _) => x,
    };
    Gradient { spread: a.spread, interpolation: a.interpolation, records, focal }
}

fn lerp_fill(a: &FillStyle, b: &FillStyle, t: f32) -> FillStyle {
    match (a, b) {
        (FillStyle::Solid(x), FillStyle::Solid(y)) => FillStyle::Solid(lerp_rgba(x, y, t)),
        (FillStyle::Linear(ma, ga), FillStyle::Linear(mb, gb)) => {
            FillStyle::Linear(lerp_matrix(ma, mb, t), lerp_gradient(ga, gb, t))
        }
        (FillStyle::Radial(ma, ga), FillStyle::Radial(mb, gb)) => {
            FillStyle::Radial(lerp_matrix(ma, mb, t), lerp_gradient(ga, gb, t))
        }
        (FillStyle::Focal(ma, ga), FillStyle::Focal(mb, gb)) => {
            FillStyle::Focal(lerp_matrix(ma, mb, t), lerp_gradient(ga, gb, t))
        }
        (
            FillStyle::Bitmap { id, matrix: ma, smoothed, repeating },
            FillStyle::Bitmap { matrix: mb, .. },
        ) => FillStyle::Bitmap { id: *id, matrix: lerp_matrix(ma, mb, t), smoothed: *smoothed, repeating: *repeating },
        _ => if t < 0.5 { a.clone() } else { b.clone() },
    }
}

fn lerp_line(a: &LineStyle, b: &LineStyle, t: f32) -> LineStyle {
    LineStyle {
        width: lerp_i(a.width as i32, b.width as i32, t).clamp(0, u16::MAX as i32) as u16,
        color: lerp_rgba(&a.color, &b.color, t),
        start_cap: a.start_cap,
        end_cap: a.end_cap,
        join: a.join,
        miter: a.miter,
        fill: match (&a.fill, &b.fill) {
            (Some(x), Some(y)) => Some(lerp_fill(x, y, t)),
            (x, _) => x.clone(),
        },
        flags: a.flags,
    }
}

fn lerp_bounds(a: &Bounds, b: &Bounds, t: f32) -> Bounds {
    let l = |x: f32, y: f32| x + (y - x) * t;
    Bounds { x0: l(a.x0, b.x0), y0: l(a.y0, b.y0), x1: l(a.x1, b.x1), y1: l(a.y1, b.y1) }
}

/// An edge as (control, anchor) deltas; a straight edge gets its midpoint as
/// control so it can blend with a curve.
fn as_curve(r: &ShapeRecord) -> Option<(i32, i32, i32, i32)> {
    match *r {
        ShapeRecord::StraightEdge { dx, dy } => {
            let (cx, cy) = (dx / 2, dy / 2);
            Some((cx, cy, dx - cx, dy - cy))
        }
        ShapeRecord::CurvedEdge { cx, cy, ax, ay } => Some((cx, cy, ax, ay)),
        _ => None,
    }
}

/// Pairs start and end records: end records carry only edges and moves, so
/// each start edge takes the next end edge, and each start style change
/// takes an end style change if one is next.
fn build(def: &MorphDef, ratio: u16) -> ShapeDef {
    let t = ratio as f32 / 65535.0;
    let (first, last) = (def.start.unpack(), def.end.unpack());
    let mut out = Vec::with_capacity(first.len());
    let mut end = last.iter().peekable();
    let mut start_pos = (0i32, 0i32);
    let mut end_pos = (0i32, 0i32);
    for rec in &first {
        match rec {
            ShapeRecord::StyleChange { move_to, fill0, fill1, line, .. } => {
                let mut end_move = None;
                if let Some(ShapeRecord::StyleChange { move_to: em, .. }) = end.peek() {
                    end_move = *em;
                    end.next();
                }
                if let Some(m) = move_to {
                    start_pos = *m;
                }
                if let Some(m) = end_move {
                    end_pos = m;
                }
                let moved = move_to.is_some() || end_move.is_some();
                out.push(ShapeRecord::StyleChange {
                    move_to: if moved {
                        Some((lerp_i(start_pos.0, end_pos.0, t), lerp_i(start_pos.1, end_pos.1, t)))
                    } else {
                        None
                    },
                    fill0: *fill0,
                    fill1: *fill1,
                    line: *line,
                    new_styles: None,
                });
            }
            edge => {
                // Skip end style changes until an edge, keeping their moves.
                let mut end_edge = None;
                for e in end.by_ref() {
                    match e {
                        ShapeRecord::StyleChange { move_to, .. } => {
                            if let Some(m) = move_to {
                                end_pos = *m;
                            }
                        }
                        other => {
                            end_edge = Some(other.clone());
                            break;
                        }
                    }
                }
                let end_edge = end_edge.unwrap_or_else(|| edge.clone());
                let out_edge = match (edge, &end_edge) {
                    (
                        ShapeRecord::StraightEdge { dx: ax, dy: ay },
                        ShapeRecord::StraightEdge { dx: bx, dy: by },
                    ) => ShapeRecord::StraightEdge { dx: lerp_i(*ax, *bx, t), dy: lerp_i(*ay, *by, t) },
                    _ => {
                        let a = as_curve(edge).unwrap_or_default();
                        let b = as_curve(&end_edge).unwrap_or_default();
                        ShapeRecord::CurvedEdge {
                            cx: lerp_i(a.0, b.0, t),
                            cy: lerp_i(a.1, b.1, t),
                            ax: lerp_i(a.2, b.2, t),
                            ay: lerp_i(a.3, b.3, t),
                        }
                    }
                };
                let advance = |p: &mut (i32, i32), r: &ShapeRecord| match *r {
                    ShapeRecord::StraightEdge { dx, dy } => *p = (p.0 + dx, p.1 + dy),
                    ShapeRecord::CurvedEdge { cx, cy, ax, ay } => *p = (p.0 + cx + ax, p.1 + cy + ay),
                    _ => {}
                };
                advance(&mut start_pos, edge);
                advance(&mut end_pos, &end_edge);
                out.push(out_edge);
            }
        }
    }
    let styles = ShapeStyles {
        fills: def.fills.iter().map(|(a, b)| lerp_fill(a, b, t)).collect(),
        lines: def.lines.iter().map(|(a, b)| lerp_line(a, b, t)).collect(),
    };
    ShapeDef::from_records(
        def.id,
        lerp_bounds(&def.start_bounds, &def.end_bounds, t),
        Some(lerp_bounds(&def.start_edge_bounds, &def.end_edge_bounds, t)),
        def.flags,
        &styles,
        &out,
    )
}

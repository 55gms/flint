//! Shape tessellation with lyon, once per scale bucket.
//!
//! Fills: for each fill style, the edges where it is fill1 (as drawn) and
//! fill0 (reversed) are chained into closed contours and filled even-odd
//! (non-zero for DefineShape4's winding flag). Strokes: each line style's
//! runs are stroked with its caps, joins and miter limit, at least one
//! device pixel wide. Each layer's fills come before its strokes.

use flint_core::fast::IntMap;
use flint_core::geom::Matrix;
use flint_core::library::{PathEdge, ShapeDef, ShapePath};
use flint_core::render::{BitmapHandle, BitmapLookup};
use flint_swf::tags::shape::{LINE_NO_CLOSE, LINE_NO_HSCALE, LINE_NO_VSCALE, SHAPE_FLAG_FILL_WINDING_RULE};
use flint_swf::{FillStyle, Gradient, LineStyle};
use lyon_tessellation::math::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, LineCap, LineJoin, StrokeOptions,
    StrokeTessellator, StrokeVertex, VertexBuffers,
};

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    /// Straight RGBA for solid draws; white otherwise.
    pub color: [u8; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    /// Colours are in the vertices.
    Solid,
    /// `matrix` maps twips to the gradient square (-16384..16384 → -1..1).
    Gradient { kind: u8, matrix: Matrix, gradient: Gradient },
    /// `matrix` maps twips to texture coordinates (0..1 across the bitmap).
    Bitmap { handle: BitmapHandle, matrix: Matrix, repeating: bool, smoothed: bool },
}

/// One draw call's worth of indices.
#[derive(Debug, Clone)]
pub struct DrawRange {
    pub paint: Paint,
    pub start: u32,
    pub count: u32,
    /// Strokes are left out when the shape is a mask.
    pub stroke: bool,
}

#[derive(Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub draws: Vec<DrawRange>,
}

/// Gradient kinds in the shader.
pub const GRAD_LINEAR: u8 = 1;
pub const GRAD_RADIAL: u8 = 2;
pub const GRAD_FOCAL: u8 = 3;

/// A shape's paints, resolved against the bitmaps known at registration.
pub struct ShapeSource {
    pub def: ShapeDef,
    pub fills: Vec<Option<Paint>>,
    pub line_paints: Vec<Option<Paint>>,
}

/// Base fill styles tessellated by `paint_for` below (lines and morphs use the
/// same fills).
pub const SUPPORTED_FILLS: &[&str] = &[
    "solid",
    "linear gradient (pad)",
    "linear gradient (reflect)",
    "linear gradient (repeat)",
    "radial gradient (pad)",
    "radial gradient (reflect)",
    "radial gradient (repeat)",
    "focal gradient (pad)",
    "focal gradient (reflect)",
    "focal gradient (repeat)",
    "bitmap (clipped, hard edges)",
    "bitmap (clipped, smoothed)",
    "bitmap (repeating, hard edges)",
    "bitmap (repeating, smoothed)",
];

fn paint_for(fill: &FillStyle, bitmaps: &dyn BitmapLookup) -> Option<(Paint, [u8; 4])> {
    let white = [255, 255, 255, 255];
    Some(match fill {
        FillStyle::Solid(c) => (Paint::Solid, [c.r, c.g, c.b, c.a]),
        FillStyle::Linear(m, g) => (gradient_paint(GRAD_LINEAR, m, g), white),
        FillStyle::Radial(m, g) => (gradient_paint(GRAD_RADIAL, m, g), white),
        FillStyle::Focal(m, g) => (gradient_paint(GRAD_FOCAL, m, g), white),
        FillStyle::Bitmap { id, matrix, smoothed, repeating } => {
            let info = bitmaps.bitmap(*id)?;
            let m = Matrix::from_swf(matrix).invert()?;
            let norm = Matrix::scale(1.0 / info.width.max(1) as f32, 1.0 / info.height.max(1) as f32);
            (Paint::Bitmap { handle: info.handle, matrix: norm.mul(&m), repeating: *repeating, smoothed: *smoothed }, white)
        }
    })
}

/// A gradient paint; its matrix maps twips to the unit gradient square.
/// A singular gradient matrix paints the first colour everywhere (as
/// Ruffle draws it): a linear gradient held at position 0.
fn gradient_paint(kind: u8, m: &flint_swf::Matrix, g: &flint_swf::Gradient) -> Paint {
    match Matrix::from_swf(m).invert() {
        Some(inv) => {
            Paint::Gradient { kind, matrix: Matrix::scale(1.0 / 16384.0, 1.0 / 16384.0).mul(&inv), gradient: g.clone() }
        }
        None => Paint::Gradient {
            kind: GRAD_LINEAR,
            matrix: Matrix { a: 0.0, b: 0.0, c: 0.0, d: 0.0, tx: -1.0, ty: 0.0 },
            gradient: g.clone(),
        },
    }
}

impl ShapeSource {
    pub fn new(def: &ShapeDef, bitmaps: &dyn BitmapLookup) -> ShapeSource {
        ShapeSource {
            def: def.clone(),
            fills: def.fills.iter().map(|f| paint_for(f, bitmaps).map(|p| p.0)).collect(),
            line_paints: def.lines.iter().map(|l| l.fill.as_ref().and_then(|f| paint_for(f, bitmaps)).map(|p| p.0)).collect(),
        }
    }
}

/// A directed run of edges.
#[derive(Clone)]
struct Seg {
    start: (i32, i32),
    edges: Vec<PathEdge>,
}

impl Seg {
    fn end(&self) -> (i32, i32) {
        self.edges.last().map(|e| e.end()).unwrap_or(self.start)
    }
}

fn reversed(p: &ShapePath) -> Seg {
    let mut edges = Vec::with_capacity(p.edges.len());
    let mut points = Vec::with_capacity(p.edges.len() + 1);
    points.push(p.start);
    for e in &p.edges {
        points.push(e.end());
    }
    for (i, e) in p.edges.iter().enumerate().rev() {
        let (x, y) = points[i];
        edges.push(match *e {
            PathEdge::Line { .. } => PathEdge::Line { x, y },
            PathEdge::Curve { cx, cy, .. } => PathEdge::Curve { cx, cy, x, y },
        });
    }
    Seg { start: p.edges.last().map(|e| e.end()).unwrap_or(p.start), edges }
}

/// Largest scale outlines are simplified for. Above it whole twips are too
/// coarse for the points in between.
const SIMPLIFY_MAX_SCALE: f32 = 2.0;

/// The outlines without detail too small to see at `scale`: within a path,
/// points closer than a fifth of a device pixel to the line past them go.
/// A path borders the fills on both of its sides, so they still meet
/// exactly.
fn simplify(paths: &[ShapePath], scale: f32) -> Vec<ShapePath> {
    let px = 20.0 / scale;
    let (flat, limit) = (0.08 * px, (0.2 * px) * (0.2 * px));
    let flat4 = 4.0 * flat;
    let flat4_sq = flat4 * flat4;
    let mut pts: Vec<(i32, i32)> = Vec::new();
    let mut keep: Vec<bool> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        // Outlines are only used for fills; stroke-only paths are read from `paths`.
        if p.fill0 == 0 && p.fill1 == 0 {
            continue;
        }
        if p.edges.len() < 2 && matches!(p.edges.first(), None | Some(PathEdge::Line { .. })) {
            out.push(p.clone());
            continue;
        }
        pts.clear();
        pts.push(p.start);
        let mut at = p.start;
        for e in &p.edges {
            if let PathEdge::Curve { cx, cy, x, y } = *e {
                // A quadratic cut into n parts is off by |a - 2c + b| / 4n².
                let (ax, ay) = (at.0 as f32, at.1 as f32);
                let (dx, dy) = (ax - 2.0 * cx as f32 + x as f32, ay - 2.0 * cy as f32 + y as f32);
                let d2 = dx * dx + dy * dy;
                if d2 > flat4_sq {
                    let n = (d2.sqrt() / flat4).sqrt().ceil().clamp(1.0, 64.0) as i32;
                    if n > 1 {
                        let inv_n = 1.0 / n as f32;
                        let (bx, by) = (2.0 * (cx as f32 - ax), 2.0 * (cy as f32 - ay));
                        for i in 1..n {
                            let t = i as f32 * inv_n;
                            pts.push(((ax + t * (bx + t * dx)).round() as i32, (ay + t * (by + t * dy)).round() as i32));
                        }
                    }
                }
            }
            at = e.end();
            pts.push(at);
        }
        // Douglas-Peucker.
        let last = pts.len() - 1;
        keep.clear();
        keep.resize(pts.len(), false);
        keep[last] = true;
        stack.push((0, last));
        while let Some((a, b)) = stack.pop() {
            if b - a < 2 {
                continue;
            }
            let (ax, ay) = (pts[a].0 as f32, pts[a].1 as f32);
            let (dx, dy) = (pts[b].0 as f32 - ax, pts[b].1 as f32 - ay);
            let len = dx * dx + dy * dy;
            let inv_len = if len > 0.0 { 1.0 / len } else { 0.0 };
            let (mut far, mut at) = (limit, 0);
            for (i, q) in pts.iter().enumerate().take(b).skip(a + 1) {
                let (qx, qy) = (q.0 as f32 - ax, q.1 as f32 - ay);
                let t = ((qx * dx + qy * dy) * inv_len).clamp(0.0, 1.0);
                let (ex, ey) = (qx - t * dx, qy - t * dy);
                let d = ex * ex + ey * ey;
                if d > far {
                    (far, at) = (d, i);
                }
            }
            if at > 0 {
                keep[at] = true;
                stack.push((a, at));
                stack.push((at, b));
            }
        }
        let edges = (1..=last).filter(|i| keep[*i]).map(|i| PathEdge::Line { x: pts[i].0, y: pts[i].1 }).collect();
        out.push(ShapePath { edges, ..*p });
    }
    out
}

/// Chains segments end to start into contours.
fn chain(segs: Vec<Seg>) -> Vec<Seg> {
    if segs.len() <= 1 {
        return segs;
    }
    let n = segs.len();
    let mut head: IntMap<(i32, i32), usize> = IntMap::with_capacity_and_hasher(n, Default::default());
    let mut next_link = vec![usize::MAX; n];
    for (i, s) in segs.iter().enumerate() {
        if let Some(prev) = head.insert(s.start, i) {
            next_link[i] = prev;
        }
    }
    let mut used = vec![false; n];
    let mut out = Vec::new();
    let mut segs: Vec<Option<Seg>> = segs.into_iter().map(Some).collect();
    for i in 0..n {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut c = segs[i].take().unwrap();
        loop {
            let end = c.end();
            if end == c.start {
                break;
            }
            let next = head.get_mut(&end).and_then(|h| {
                let mut cur = *h;
                while cur != usize::MAX {
                    let nxt = next_link[cur];
                    if !used[cur] {
                        *h = nxt;
                        return Some(cur);
                    }
                    cur = nxt;
                }
                *h = usize::MAX;
                None
            });
            let Some(j) = next else {
                break;
            };
            used[j] = true;
            let s = segs[j].take().unwrap();
            c.edges.extend(s.edges);
        }
        out.push(c);
    }
    out
}

fn add_to_path(b: &mut lyon_tessellation::path::path::Builder, s: &Seg, close: bool) {
    b.begin(point(s.start.0 as f32, s.start.1 as f32));
    for e in &s.edges {
        match *e {
            PathEdge::Line { x, y } => {
                b.line_to(point(x as f32, y as f32));
            }
            PathEdge::Curve { cx, cy, x, y } => {
                b.quadratic_bezier_to(point(cx as f32, cy as f32), point(x as f32, y as f32));
            }
        }
    }
    b.end(close);
}

fn cap(c: u8) -> LineCap {
    match c {
        1 => LineCap::Butt,
        2 => LineCap::Square,
        _ => LineCap::Round,
    }
}

pub struct Tessellator {
    fill: FillTessellator,
    stroke: StrokeTessellator,
}

impl Default for Tessellator {
    fn default() -> Self {
        Tessellator { fill: FillTessellator::new(), stroke: StrokeTessellator::new() }
    }
}

impl Tessellator {
    /// Tessellates `src` for `scale` device pixels per shape pixel.
    pub fn tessellate(&mut self, src: &ShapeSource, scale: f32) -> Mesh {
        let def = &src.def;
        let scale = scale.max(1e-3);
        // 0.25 device px, in twips.
        let tolerance = (0.25 * 20.0 / scale).max(0.01);
        let min_width = 20.0 / scale;
        let rule = if def.flags & SHAPE_FLAG_FILL_WINDING_RULE != 0 { FillRule::NonZero } else { FillRule::EvenOdd };
        let mut mesh = Mesh::default();
        let paths = def.paths.unpack();
        let has_fills = !def.fills.is_empty();
        let has_lines = !def.lines.is_empty();
        let simple = (has_fills && scale <= SIMPLIFY_MAX_SCALE).then(|| simplify(&paths, scale));
        // Bucket fill segments in a single pass instead of scanning all paths per fill style.
        let mut fill_buckets: Vec<Vec<Seg>> = if has_fills { (0..def.fills.len()).map(|_| Vec::new()).collect() } else { Vec::new() };
        if has_fills {
            for p in simple.as_deref().unwrap_or(&paths) {
                let f0 = p.fill0 as usize;
                let f1 = p.fill1 as usize;
                if f1 > 0 && f1 <= fill_buckets.len() {
                    fill_buckets[f1 - 1].push(Seg { start: p.start, edges: p.edges.clone() });
                }
                if f0 > 0 && f0 <= fill_buckets.len() {
                    fill_buckets[f0 - 1].push(reversed(p));
                }
            }
        }
        // Bucket stroke polylines in a single pass.
        let mut line_buckets: Vec<Vec<Seg>> = if has_lines { (0..def.lines.len()).map(|_| Vec::new()).collect() } else { Vec::new() };
        if has_lines {
            for p in paths {
                let li = p.line as usize;
                if li > 0 && li <= line_buckets.len() {
                    let polys = &mut line_buckets[li - 1];
                    match polys.last_mut() {
                        Some(s) if s.end() == p.start => s.edges.extend(p.edges),
                        _ => polys.push(Seg { start: p.start, edges: p.edges }),
                    }
                }
            }
        }
        // A style index can appear in several layers (the drawing API reuses one
        // line style across fills), and each of those layers draws all of its
        // paths: hand the bucket over only at its last use.
        let mut fill_uses = vec![0u32; fill_buckets.len()];
        let mut line_uses = vec![0u32; line_buckets.len()];
        for layer in def.layers.iter() {
            for fi in layer.fills.clone() {
                if let Some(n) = fill_uses.get_mut(fi as usize) {
                    *n += 1;
                }
            }
            for li in layer.lines.clone() {
                if let Some(n) = line_uses.get_mut(li as usize) {
                    *n += 1;
                }
            }
        }
        fn use_bucket(buckets: &mut [Vec<Seg>], uses: &mut [u32], i: usize) -> Vec<Seg> {
            uses[i] -= 1;
            if uses[i] == 0 { std::mem::take(&mut buckets[i]) } else { buckets[i].clone() }
        }
        for layer in def.layers.iter() {
            for fi in layer.fills.clone() {
                let Some(paint) = src.fills.get(fi as usize).cloned().flatten() else {
                    continue;
                };
                let segs = use_bucket(&mut fill_buckets, &mut fill_uses, fi as usize);
                if segs.is_empty() {
                    continue;
                }
                let mut b = Path::builder();
                for s in chain(segs) {
                    add_to_path(&mut b, &s, true);
                }
                let path = b.build();
                let color = match &def.fills[fi as usize] {
                    FillStyle::Solid(c) => [c.r, c.g, c.b, c.a],
                    _ => [255; 4],
                };
                let opts = FillOptions::default().with_tolerance(tolerance).with_fill_rule(rule);
                self.emit(&mut mesh, paint, false, |t, buf| {
                    let mut bb = BuffersBuilder::new(buf, |v: FillVertex| {
                        let p = v.position();
                        Vertex { x: p.x, y: p.y, color }
                    });
                    t.fill.tessellate_path(&path, &opts, &mut bb).is_ok()
                });
            }
            for li in layer.lines.clone() {
                let style: &LineStyle = &def.lines[li as usize];
                let (paint, color) = match &style.fill {
                    Some(_) => match src.line_paints.get(li as usize).cloned().flatten() {
                        Some(p) => (p, [255; 4]),
                        None => continue,
                    },
                    None => (Paint::Solid, [style.color.r, style.color.g, style.color.b, style.color.a]),
                };
                let polys = use_bucket(&mut line_buckets, &mut line_uses, li as usize);
                if polys.is_empty() {
                    continue;
                }
                let no_close = style.flags & LINE_NO_CLOSE != 0;
                // Scaling strokes are at least 1 px (20 twips) wide in the
                // shape's own space, so a thin line grows with the shape
                // (as Ruffle draws them). Width 0 is a true hairline: 1
                // device pixel at any scale.
                let mut width = if style.width == 0 { 0.0 } else { (style.width as f32).max(20.0) };
                if style.flags & (LINE_NO_HSCALE | LINE_NO_VSCALE) != 0 {
                    // Non-scaling: the width is in device pixels whatever
                    // the shape's scale.
                    width = style.width as f32 / scale;
                }
                let width = width.max(min_width);
                let join = match style.join {
                    1 => LineJoin::Bevel,
                    2 => {
                        let m = style.miter.unwrap_or(3.0);
                        if m >= StrokeOptions::MINIMUM_MITER_LIMIT {
                            LineJoin::MiterClip
                        } else {
                            LineJoin::Bevel
                        }
                    }
                    _ => LineJoin::Round,
                };
                let mut opts = StrokeOptions::default()
                    .with_tolerance(tolerance)
                    .with_line_width(width)
                    .with_start_cap(cap(style.start_cap))
                    .with_end_cap(cap(style.end_cap))
                    .with_line_join(join);
                if style.join == 2 {
                    opts = opts.with_miter_limit(style.miter.unwrap_or(3.0).max(StrokeOptions::MINIMUM_MITER_LIMIT));
                }
                let mut b = Path::builder();
                for s in &polys {
                    let closed = !no_close && s.end() == s.start && !s.edges.is_empty();
                    add_to_path(&mut b, s, closed);
                }
                let path = b.build();
                self.emit(&mut mesh, paint, true, |t, buf| {
                    let mut bb = BuffersBuilder::new(buf, |v: StrokeVertex| {
                        let p = v.position();
                        Vertex { x: p.x, y: p.y, color }
                    });
                    t.stroke.tessellate_path(&path, &opts, &mut bb).is_ok()
                });
            }
        }
        mesh
    }

    /// Runs one tessellation into the mesh and records its draw range,
    /// merging into the previous range when both are solid fills (or both
    /// solid strokes).
    fn emit(
        &mut self,
        mesh: &mut Mesh,
        paint: Paint,
        stroke: bool,
        f: impl FnOnce(&mut Self, &mut VertexBuffers<Vertex, u32>) -> bool,
    ) {
        let (verts, start) = (mesh.vertices.len(), mesh.indices.len() as u32);
        // Straight onto the end of the mesh; the builder counts from there.
        let mut buf =
            VertexBuffers { vertices: std::mem::take(&mut mesh.vertices), indices: std::mem::take(&mut mesh.indices) };
        let ok = f(self, &mut buf);
        mesh.vertices = buf.vertices;
        mesh.indices = buf.indices;
        let count = mesh.indices.len() as u32 - start;
        if !ok || count < 3 {
            mesh.vertices.truncate(verts);
            mesh.indices.truncate(start as usize);
            return;
        }
        if let Some(last) = mesh.draws.last_mut() {
            if last.paint == Paint::Solid && paint == Paint::Solid && last.stroke == stroke && last.start + last.count == start {
                last.count += count;
                return;
            }
        }
        mesh.draws.push(DrawRange { paint, start, count, stroke });
    }
}

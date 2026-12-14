//! The MovieClip drawing API (beginFill, lineTo …) built into a `ShapeDef`
//! that is drawn under the clip's children. Coordinates are twips.

use std::rc::Rc;

use flint_swf::{FillStyle, Gradient, LineStyle, Rgba};

use crate::geom::Bounds;
use crate::library::{CharacterId, PathEdge, ShapeDef, ShapePath, StyleLayer, path_bounds};
use crate::paths::PackedPaths;

#[derive(Debug, Clone, Default)]
pub struct Drawing {
    fills: Vec<FillStyle>,
    lines: Vec<LineStyle>,
    layers: Vec<StyleLayer>,
    paths: Vec<ShapePath>,
    /// The fill being drawn (1-based index) and its finished subpaths.
    fill: Option<u32>,
    fill_paths: Vec<ShapePath>,
    fill_cur: Option<ShapePath>,
    /// The line style (1-based index) and the stroke being drawn.
    line: Option<u32>,
    stroke: Option<ShapePath>,
    pen: (i32, i32),
    /// The SWF its bitmap fills are from (the high half of a character).
    pub swf: CharacterId,
    /// Bumped on every change; the player re-registers the shape.
    pub version: u32,
    shape: Option<Rc<ShapeDef>>,
    /// Stroked bounds of everything drawn so far.
    pub bounds: Bounds,
}

fn path(start: (i32, i32), fill: u32, line: u32) -> ShapePath {
    ShapePath { fill0: 0, fill1: fill, line, start, edges: Vec::new() }
}

impl Drawing {
    fn changed(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.shape = None;
    }

    pub fn clear(&mut self) {
        let (v, swf) = (self.version, self.swf);
        *self = Drawing::default();
        (self.version, self.swf) = (v, swf);
        self.changed();
    }

    /// Closes the fill's current subpath back to where it started.
    fn close_fill_subpath(&mut self) {
        if let Some(mut p) = self.fill_cur.take() {
            if !p.edges.is_empty() {
                let end = p.edges.last().unwrap().end();
                if end != p.start {
                    p.edges.push(PathEdge::Line { x: p.start.0, y: p.start.1 });
                }
                self.fill_paths.push(p);
            }
        }
    }

    fn end_stroke(&mut self) {
        if let Some(p) = self.stroke.take() {
            if !p.edges.is_empty() {
                let li = p.line - 1;
                self.paths.push(p);
                self.layers.push(StyleLayer { fills: 0..0, lines: li..li + 1 });
            }
        }
    }

    pub fn begin_fill(&mut self, style: FillStyle) {
        self.end_fill();
        self.fills.push(style);
        let idx = self.fills.len() as u32;
        self.fill = Some(idx);
        self.fill_cur = Some(path(self.pen, idx, 0));
        self.changed();
    }

    pub fn end_fill(&mut self) {
        let Some(idx) = self.fill.take() else {
            return;
        };
        self.close_fill_subpath();
        if !self.fill_paths.is_empty() {
            // Strokes drawn while filling go above the fill.
            let stroke = self.stroke.take();
            let fi = idx - 1;
            self.paths.append(&mut self.fill_paths);
            self.layers.push(StyleLayer { fills: fi..fi + 1, lines: 0..0 });
            self.stroke = stroke;
            self.end_stroke();
            if let Some(l) = self.line {
                self.stroke = Some(path(self.pen, 0, l));
            }
        }
        self.fill_paths.clear();
        self.changed();
    }

    /// `None` stops drawing lines.
    pub fn line_style(&mut self, style: Option<LineStyle>) {
        self.end_stroke();
        match style {
            Some(s) => {
                self.lines.push(s);
                let idx = self.lines.len() as u32;
                self.line = Some(idx);
                self.stroke = Some(path(self.pen, 0, idx));
            }
            None => self.line = None,
        }
        self.changed();
    }

    /// Paints the current line with a fill.
    pub fn line_fill(&mut self, fill: FillStyle) {
        if let Some(mut s) = self.line.and_then(|l| self.lines.get(l as usize - 1)).cloned() {
            s.fill = Some(fill);
            s.flags |= flint_swf::tags::shape::LINE_HAS_FILL;
            self.line_style(Some(s));
        }
    }

    pub fn move_to(&mut self, x: i32, y: i32) {
        self.pen = (x, y);
        if let Some(f) = self.fill {
            self.close_fill_subpath();
            self.fill_cur = Some(path(self.pen, f, 0));
        }
        if let Some(l) = self.line {
            if self.stroke.as_ref().is_some_and(|s| !s.edges.is_empty()) {
                self.end_stroke();
            }
            self.stroke = Some(path(self.pen, 0, l));
        }
    }

    fn edge(&mut self, e: PathEdge) {
        if let Some(p) = self.fill_cur.as_mut() {
            p.edges.push(e);
        }
        if let Some(p) = self.stroke.as_mut() {
            p.edges.push(e);
        }
        self.pen = e.end();
        self.changed();
    }

    pub fn line_to(&mut self, x: i32, y: i32) {
        self.edge(PathEdge::Line { x, y });
    }

    pub fn curve_to(&mut self, cx: i32, cy: i32, x: i32, y: i32) {
        self.edge(PathEdge::Curve { cx, cy, x, y });
    }

    pub fn pen(&self) -> (i32, i32) {
        self.pen
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
            && self.fill_paths.is_empty()
            && self.fill_cur.as_ref().is_none_or(|p| p.edges.is_empty())
            && self.stroke.as_ref().is_none_or(|p| p.edges.is_empty())
    }

    /// The shape to draw: finished paths plus the ones in progress (Flash
    /// shows an open fill as if closed).
    pub fn shape(&mut self) -> Rc<ShapeDef> {
        if let Some(s) = &self.shape {
            return s.clone();
        }
        let def = self.build();
        self.bounds = def.bounds;
        self.shape = Some(def.clone());
        def
    }

    /// The cached shape, or a fresh build (hit tests between frames).
    pub fn current(&self) -> Rc<ShapeDef> {
        match &self.shape {
            Some(s) => s.clone(),
            None => self.build(),
        }
    }

    fn build(&self) -> Rc<ShapeDef> {
        let mut paths = self.paths.clone();
        let mut layers = self.layers.clone();
        if let Some(f) = self.fill {
            let mut pending: Vec<ShapePath> = self.fill_paths.clone();
            if let Some(p) = self.fill_cur.clone() {
                if !p.edges.is_empty() {
                    let mut p = p;
                    let end = p.edges.last().unwrap().end();
                    if end != p.start {
                        p.edges.push(PathEdge::Line { x: p.start.0, y: p.start.1 });
                    }
                    pending.push(p);
                }
            }
            if !pending.is_empty() {
                paths.extend(pending);
                layers.push(StyleLayer { fills: f - 1..f, lines: 0..0 });
            }
        }
        if let Some(p) = self.stroke.clone() {
            if !p.edges.is_empty() {
                let li = p.line - 1;
                paths.push(p);
                layers.push(StyleLayer { fills: 0..0, lines: li..li + 1 });
            }
        }
        let mut b = path_bounds(&paths);
        let max_w = self.lines.iter().map(|l| l.width).max().unwrap_or(0) as f32;
        if !b.is_empty() && max_w > 0.0 {
            b = b.grow(max_w / 2.0, max_w / 2.0);
        }
        let mut deps = Vec::new();
        for f in self.fills.iter().chain(self.lines.iter().filter_map(|l| l.fill.as_ref())) {
            if let FillStyle::Bitmap { id, .. } = f {
                let dep = crate::library::sibling(self.swf, *id);
                if *id != 0xffff && !deps.contains(&dep) {
                    deps.push(dep);
                }
            }
        }
        Rc::new(ShapeDef {
            id: self.swf,
            bounds: b,
            edge_bounds: path_bounds(&paths),
            flags: 0,
            fills: self.fills.clone().into(),
            lines: self.lines.clone().into(),
            layers: layers.into(),
            paths: Rc::new(PackedPaths::pack(&paths)),
            bitmap_deps: deps.into(),
        })
    }
}

/// A solid fill from 0xRRGGBB and alpha 0-100.
pub fn solid(color: u32, alpha: f64) -> FillStyle {
    FillStyle::Solid(rgba(color, alpha))
}

pub fn rgba(color: u32, alpha: f64) -> Rgba {
    let a = (alpha.clamp(0.0, 100.0) * 2.55).round() as u8;
    Rgba { r: (color >> 16) as u8, g: (color >> 8) as u8, b: color as u8, a }
}

/// A gradient fill. `matrix` is the ActionScript matrix (pixels); ratios
/// are 0-255.
pub fn gradient(radial: bool, colors: &[u32], alphas: &[f64], ratios: &[f64], m: [f64; 6], spread: &str, interp: &str, focal: f64) -> FillStyle {
    let n = colors.len().min(alphas.len()).min(ratios.len()).min(15);
    let records = (0..n).map(|i| (ratios[i].clamp(0.0, 255.0) as u8, rgba(colors[i], alphas[i]))).collect();
    let g = Gradient {
        spread: match spread {
            "reflect" => 1,
            "repeat" => 2,
            _ => 0,
        },
        interpolation: if interp == "linearRGB" { 1 } else { 0 },
        records,
        focal: if focal != 0.0 { Some(focal as f32) } else { None },
    };
    let matrix = flint_swf::Matrix {
        a: m[0] as f32,
        b: m[1] as f32,
        c: m[2] as f32,
        d: m[3] as f32,
        tx: (m[4] * 20.0) as i32,
        ty: (m[5] * 20.0) as i32,
    };
    if radial {
        if g.focal.is_some() { FillStyle::Focal(matrix, g) } else { FillStyle::Radial(matrix, g) }
    } else {
        FillStyle::Linear(matrix, g)
    }
}

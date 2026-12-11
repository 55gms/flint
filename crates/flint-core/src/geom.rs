//! Float geometry shared by the core and the renderer: an affine matrix, a
//! colour transform and an axis-aligned box.

/// `x' = a*x + c*y + tx`, `y' = b*x + d*y + ty`. Inside the display tree the
/// units are twips; in render commands a matrix maps a character's twips to
/// device pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Matrix {
    fn default() -> Self {
        Matrix::IDENTITY
    }
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    pub fn from_swf(m: &flint_swf::Matrix) -> Matrix {
        Matrix { a: m.a, b: m.b, c: m.c, d: m.d, tx: m.tx as f32, ty: m.ty as f32 }
    }

    pub fn scale(sx: f32, sy: f32) -> Matrix {
        Matrix { a: sx, d: sy, ..Matrix::IDENTITY }
    }

    pub fn translate(tx: f32, ty: f32) -> Matrix {
        Matrix { tx, ty, ..Matrix::IDENTITY }
    }

    /// `self * o`: applies `o` first, then `self`.
    pub fn mul(&self, o: &Matrix) -> Matrix {
        Matrix {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            tx: self.a * o.tx + self.c * o.ty + self.tx,
            ty: self.b * o.tx + self.d * o.ty + self.ty,
        }
    }

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.tx, self.b * x + self.d * y + self.ty)
    }

    pub fn det(&self) -> f32 {
        self.a * self.d - self.b * self.c
    }

    /// The inverse, or `None` for a degenerate matrix.
    pub fn invert(&self) -> Option<Matrix> {
        let det = self.det();
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let a = self.d / det;
        let b = -self.b / det;
        let c = -self.c / det;
        let d = self.a / det;
        Some(Matrix {
            a,
            b,
            c,
            d,
            tx: -(a * self.tx + c * self.ty),
            ty: -(b * self.tx + d * self.ty),
        })
    }

    /// The average linear scale (square root of the area scale).
    pub fn mean_scale(&self) -> f32 {
        self.det().abs().sqrt()
    }

    /// Lengths of the transformed unit x and y vectors.
    pub fn axis_scales(&self) -> (f32, f32) {
        ((self.a * self.a + self.b * self.b).sqrt(), (self.c * self.c + self.d * self.d).sqrt())
    }

    pub fn lerp(&self, o: &Matrix, t: f32) -> Matrix {
        let l = |x: f32, y: f32| x + (y - x) * t;
        Matrix {
            a: l(self.a, o.a),
            b: l(self.b, o.b),
            c: l(self.c, o.c),
            d: l(self.d, o.d),
            tx: l(self.tx, o.tx),
            ty: l(self.ty, o.ty),
        }
    }
}

/// `out = clamp(in * mult + add)` on straight (not premultiplied) RGBA in
/// 0..=255. `mult` 1.0 and `add` 0 are the identity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorTransform {
    pub mult: [f32; 4],
    pub add: [f32; 4],
}

impl Default for ColorTransform {
    fn default() -> Self {
        ColorTransform::IDENTITY
    }
}

impl ColorTransform {
    pub const IDENTITY: ColorTransform = ColorTransform { mult: [1.0; 4], add: [0.0; 4] };

    pub fn from_swf(c: &flint_swf::ColorTransform) -> ColorTransform {
        let mut out = ColorTransform::IDENTITY;
        for i in 0..4 {
            out.mult[i] = c.mult[i] as f32 / 256.0;
            out.add[i] = c.add[i] as f32;
        }
        out
    }

    /// Multiplies colours by `r, g, b, a` in 0..=255 (a glyph's colour).
    pub fn tint(r: u8, g: u8, b: u8, a: u8) -> ColorTransform {
        ColorTransform {
            mult: [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0],
            add: [0.0; 4],
        }
    }

    /// `self` applied after `child`.
    pub fn mul(&self, child: &ColorTransform) -> ColorTransform {
        let mut out = ColorTransform::IDENTITY;
        for i in 0..4 {
            out.mult[i] = self.mult[i] * child.mult[i];
            out.add[i] = child.add[i] * self.mult[i] + self.add[i];
        }
        out
    }

    pub fn is_identity(&self) -> bool {
        *self == ColorTransform::IDENTITY
    }

    /// True when everything drawn through it is fully transparent.
    pub fn is_invisible(&self) -> bool {
        self.mult[3] <= 0.0 && self.add[3] <= 0.0
    }
}

/// An axis-aligned box. `EMPTY` has `x0 > x1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Default for Bounds {
    fn default() -> Self {
        Bounds::EMPTY
    }
}

impl Bounds {
    pub const EMPTY: Bounds =
        Bounds { x0: f32::INFINITY, y0: f32::INFINITY, x1: f32::NEG_INFINITY, y1: f32::NEG_INFINITY };

    pub fn from_swf(r: &flint_swf::Rect) -> Bounds {
        Bounds { x0: r.x_min as f32, y0: r.y_min as f32, x1: r.x_max as f32, y1: r.y_max as f32 }
    }

    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Bounds {
        Bounds { x0, y0, x1, y1 }
    }

    pub fn is_empty(&self) -> bool {
        !(self.x0 <= self.x1 && self.y0 <= self.y1)
    }

    pub fn width(&self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }

    pub fn add_point(&mut self, x: f32, y: f32) {
        self.x0 = self.x0.min(x);
        self.y0 = self.y0.min(y);
        self.x1 = self.x1.max(x);
        self.y1 = self.y1.max(y);
    }

    pub fn union(&self, o: &Bounds) -> Bounds {
        if o.is_empty() {
            return *self;
        }
        if self.is_empty() {
            return *o;
        }
        Bounds {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    pub fn intersect(&self, o: &Bounds) -> Bounds {
        Bounds {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }

    pub fn grow(&self, dx: f32, dy: f32) -> Bounds {
        if self.is_empty() {
            return *self;
        }
        Bounds { x0: self.x0 - dx, y0: self.y0 - dy, x1: self.x1 + dx, y1: self.y1 + dy }
    }

    /// The box around this box's four transformed corners.
    pub fn transform(&self, m: &Matrix) -> Bounds {
        if self.is_empty() {
            return *self;
        }
        let mut out = Bounds::EMPTY;
        for (x, y) in [(self.x0, self.y0), (self.x1, self.y0), (self.x0, self.y1), (self.x1, self.y1)] {
            let (px, py) = m.apply(x, y);
            out.add_point(px, py);
        }
        out
    }
}

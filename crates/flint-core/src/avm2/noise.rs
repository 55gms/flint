//! Perlin noise as BitmapData.perlinNoise makes it: the W3C's reference
//! code for feTurbulence (SVG 1.1, Copyright 2015 W3C, MIT, ERCIM, Keio,
//! Beihang) with per-octave offsets, after Ruffle's port of it.

const M: i64 = 2147483647;
const SIZE: usize = 0x100;
const N: i32 = 0x1000;

fn random(seed: i64) -> i64 {
    let r = 16807 * (seed % 127773) - 2836 * (seed / 127773);
    if r <= 0 { r + M } else { r }
}

pub struct Noise {
    lattice: [usize; SIZE * 2 + 2],
    gradient: Box<[[[f64; 2]; SIZE * 2 + 2]; 4]>,
}

/// What to wrap by when stitching: width, height, first x, first y.
type Stitch = (i32, i32, i32, i32);

impl Noise {
    pub fn new(seed: i64) -> Noise {
        let mut s = if seed <= 0 { -(seed % (M - 1)) + 1 } else { seed }.min(M - 1);
        let mut lattice = [0; SIZE * 2 + 2];
        let mut gradient = Box::new([[[0.0; 2]; SIZE * 2 + 2]; 4]);
        for g in gradient.iter_mut() {
            for i in 0..SIZE {
                lattice[i] = i;
                for j in 0..2 {
                    s = random(s);
                    g[i][j] = (s % (SIZE * 2) as i64 - SIZE as i64) as f64 / SIZE as f64;
                }
                let l = (g[i][0] * g[i][0] + g[i][1] * g[i][1]).sqrt();
                g[i][0] /= l;
                g[i][1] /= l;
            }
        }
        for i in (1..SIZE).rev() {
            s = random(s);
            lattice.swap(i, (s % SIZE as i64) as usize);
        }
        for i in 0..SIZE + 2 {
            lattice[SIZE + i] = lattice[i];
            for g in gradient.iter_mut() {
                g[SIZE + i] = g[i];
            }
        }
        Noise { lattice, gradient }
    }

    fn at(&self, ch: usize, x: f64, y: f64, st: Option<Stitch>) -> f64 {
        let (tx, ty) = (x + N as f64, y + N as f64);
        let (mut x0, mut y0) = (tx as i32, ty as i32);
        let (rx, ry) = (tx - x0 as f64, ty - y0 as f64);
        let (mut x1, mut y1) = (x0 + 1, y0 + 1);
        if let Some((w, h, wx, wy)) = st {
            for v in [&mut x0, &mut x1] {
                *v -= if *v >= wx { w } else { 0 };
            }
            for v in [&mut y0, &mut y1] {
                *v -= if *v >= wy { h } else { 0 };
            }
        }
        let m = |v: i32| (v & 0xff) as usize;
        let (i, j) = (self.lattice[m(x0)], self.lattice[m(x1)]);
        let g = &self.gradient[ch];
        let dot = |b: usize, x: f64, y: f64| {
            let q = g[self.lattice[b]];
            x * q[0] + y * q[1]
        };
        let curve = |t: f64| t * t * (3.0 - 2.0 * t);
        let lerp = |t: f64, a: f64, b: f64| a + t * (b - a);
        let (sx, sy) = (curve(rx), curve(ry));
        let a = lerp(sx, dot(i + m(y0), rx, ry), dot(j + m(y0), rx - 1.0, ry));
        let b = lerp(sx, dot(i + m(y1), rx, ry - 1.0), dot(j + m(y1), rx - 1.0, ry - 1.0));
        lerp(sy, a, b)
    }

    pub fn turbulence(&self, ch: usize, p: (f64, f64), mut freq: (f64, f64), fractal: bool, stitch: Option<(f64, f64)>, offsets: &[(f64, f64)]) -> f64 {
        let mut st = None;
        if let Some((w, h)) = stitch {
            let fit = |f: f64, size: f64| {
                let (lo, hi) = ((size * f).floor() / size, (size * f).ceil() / size);
                if f == 0.0 || f / lo < hi / f { if f == 0.0 { f } else { lo } } else { hi }
            };
            freq = (fit(freq.0, w), fit(freq.1, h));
            let (sw, sh) = ((w * freq.0 + 0.5) as i32, (h * freq.1 + 0.5) as i32);
            st = Some((sw, sh, N + sw, N + sh));
        }
        let (mut sum, mut ratio) = (0.0, 1.0);
        for o in offsets {
            let n = self.at(ch, (p.0 + o.0) * freq.0 * ratio, (p.1 + o.1) * freq.1 * ratio, st);
            sum += if fractal { n } else { n.abs() } / ratio;
            ratio *= 2.0;
            st = st.map(|(w, h, x, y)| (w * 2, h * 2, 2 * x - N, 2 * y - N));
        }
        sum
    }
}

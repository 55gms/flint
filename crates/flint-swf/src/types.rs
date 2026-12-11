//! Records shared by many tags: rectangles, matrices, colours, gradients,
//! blend modes and filters. Layouts follow the SWF File Format Spec v19.

use crate::error::{Result, SwfError};
use crate::read::Reader;

/// 1/20 of a pixel.
pub type Twips = i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x_min: Twips,
    pub x_max: Twips,
    pub y_min: Twips,
    pub y_max: Twips,
}

impl Rect {
    pub fn read(r: &mut Reader) -> Result<Rect> {
        let mut b = r.bits();
        let n = b.ubits(5)?;
        Ok(Rect {
            x_min: b.sbits(n)?,
            x_max: b.sbits(n)?,
            y_min: b.sbits(n)?,
            y_max: b.sbits(n)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub fn read(r: &mut Reader) -> Result<Rgb> {
        Ok(Rgb {
            r: r.u8()?,
            g: r.u8()?,
            b: r.u8()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    /// R, G, B, A in that order.
    pub fn read(r: &mut Reader) -> Result<Rgba> {
        Ok(Rgba {
            r: r.u8()?,
            g: r.u8()?,
            b: r.u8()?,
            a: r.u8()?,
        })
    }

    /// R, G, B with alpha 255.
    pub fn read_rgb(r: &mut Reader) -> Result<Rgba> {
        let c = Rgb::read(r)?;
        Ok(Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: 255,
        })
    }
}

/// `x' = a*x + c*y + tx`, `y' = b*x + d*y + ty`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: Twips,
    pub ty: Twips,
}

impl Default for Matrix {
    fn default() -> Self {
        Matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 0,
            ty: 0,
        }
    }
}

impl Matrix {
    pub fn read(r: &mut Reader) -> Result<Matrix> {
        let mut m = Matrix::default();
        let mut b = r.bits();
        if b.flag()? {
            let n = b.ubits(5)?;
            m.a = b.fbits(n)?;
            m.d = b.fbits(n)?;
        }
        if b.flag()? {
            let n = b.ubits(5)?;
            m.b = b.fbits(n)?;
            m.c = b.fbits(n)?;
        }
        let n = b.ubits(5)?;
        m.tx = b.sbits(n)?;
        m.ty = b.sbits(n)?;
        Ok(m)
    }
}

/// Raw 8.8 fixed values in R, G, B, A order. Defaults are 256 (x1.0) and 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorTransform {
    pub mult: [i16; 4],
    pub add: [i16; 4],
}

impl Default for ColorTransform {
    fn default() -> Self {
        ColorTransform {
            mult: [256; 4],
            add: [0; 4],
        }
    }
}

impl ColorTransform {
    /// CXFORM (`with_alpha` false) or CXFORMWITHALPHA (true).
    pub fn read(r: &mut Reader, with_alpha: bool) -> Result<ColorTransform> {
        let mut t = ColorTransform::default();
        let mut b = r.bits();
        let has_add = b.flag()?;
        let has_mult = b.flag()?;
        let n = b.ubits(4)?;
        let count = if with_alpha { 4 } else { 3 };
        if has_mult {
            for i in 0..count {
                t.mult[i] = b.sbits(n)? as i16;
            }
        }
        if has_add {
            for i in 0..count {
                t.add[i] = b.sbits(n)? as i16;
            }
        }
        Ok(t)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub spread: u8,
    pub interpolation: u8,
    /// (ratio, colour)
    pub records: Vec<(u8, Rgba)>,
    /// Focal point, 8.8 fixed as f32, for a focal gradient.
    pub focal: Option<f32>,
}

impl Gradient {
    /// GRADIENT / FOCALGRADIENT. `with_alpha` is true for DefineShape3 and
    /// later (RGBA records).
    pub fn read(r: &mut Reader, with_alpha: bool, focal: bool) -> Result<Gradient> {
        let flags = r.u8()?;
        let count = (flags & 0x0f) as usize;
        let mut records = Vec::with_capacity(count);
        for _ in 0..count {
            let ratio = r.u8()?;
            let color = if with_alpha {
                Rgba::read(r)?
            } else {
                Rgba::read_rgb(r)?
            };
            records.push((ratio, color));
        }
        let focal = if focal { Some(r.fixed8()?) } else { None };
        Ok(Gradient {
            spread: flags >> 6,
            interpolation: (flags >> 4) & 3,
            records,
            focal,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Layer,
    Multiply,
    Screen,
    Lighten,
    Darken,
    Difference,
    Add,
    Subtract,
    Invert,
    Alpha,
    Erase,
    Overlay,
    HardLight,
}

impl BlendMode {
    /// 0 and 1 are both Normal; values above 14 are `None`.
    pub fn from_u8(v: u8) -> Option<BlendMode> {
        Some(match v {
            0 | 1 => BlendMode::Normal,
            2 => BlendMode::Layer,
            3 => BlendMode::Multiply,
            4 => BlendMode::Screen,
            5 => BlendMode::Lighten,
            6 => BlendMode::Darken,
            7 => BlendMode::Difference,
            8 => BlendMode::Add,
            9 => BlendMode::Subtract,
            10 => BlendMode::Invert,
            11 => BlendMode::Alpha,
            12 => BlendMode::Erase,
            13 => BlendMode::Overlay,
            14 => BlendMode::HardLight,
            _ => return None,
        })
    }
}

/// A gradient filter's colour stops: `(ratio, colour)`.
pub type FilterStops = Vec<(u8, Rgba)>;

#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    DropShadow {
        color: Rgba,
        blur_x: f32,
        blur_y: f32,
        angle: f32,
        distance: f32,
        strength: f32,
        inner: bool,
        knockout: bool,
        composite_source: bool,
        passes: u8,
    },
    Blur {
        blur_x: f32,
        blur_y: f32,
        passes: u8,
    },
    Glow {
        color: Rgba,
        blur_x: f32,
        blur_y: f32,
        strength: f32,
        inner: bool,
        knockout: bool,
        composite_source: bool,
        passes: u8,
    },
    Bevel {
        shadow: Rgba,
        highlight: Rgba,
        blur_x: f32,
        blur_y: f32,
        angle: f32,
        distance: f32,
        strength: f32,
        inner: bool,
        knockout: bool,
        composite_source: bool,
        on_top: bool,
        passes: u8,
    },
    GradientGlow {
        stops: FilterStops,
        blur_x: f32,
        blur_y: f32,
        angle: f32,
        distance: f32,
        strength: f32,
        inner: bool,
        knockout: bool,
        composite_source: bool,
        on_top: bool,
        passes: u8,
    },
    Convolution {
        matrix_x: u8,
        matrix_y: u8,
        divisor: f32,
        bias: f32,
        matrix: Vec<f32>,
        default_color: Rgba,
        clamp: bool,
        preserve_alpha: bool,
    },
    ColorMatrix {
        matrix: [f32; 20],
    },
    GradientBevel {
        stops: FilterStops,
        blur_x: f32,
        blur_y: f32,
        angle: f32,
        distance: f32,
        strength: f32,
        inner: bool,
        knockout: bool,
        composite_source: bool,
        on_top: bool,
        passes: u8,
    },
}

fn read_stops(r: &mut Reader, n: usize) -> Result<FilterStops> {
    let mut colors = Vec::with_capacity(n);
    for _ in 0..n {
        colors.push(Rgba::read(r)?);
    }
    let mut stops = Vec::with_capacity(n);
    for c in colors {
        stops.push((r.u8()?, c));
    }
    Ok(stops)
}

impl Filter {
    /// FILTERLIST: a count byte, then that many filters.
    pub fn read_list(r: &mut Reader) -> Result<Vec<Filter>> {
        let n = r.u8()? as usize;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(Filter::read(r)?);
        }
        Ok(out)
    }

    /// One FILTER: an id byte, then its record.
    pub fn read(r: &mut Reader) -> Result<Filter> {
        let id = r.u8()?;
        Ok(match id {
            0 => {
                let color = Rgba::read(r)?;
                let (blur_x, blur_y) = (r.fixed16()?, r.fixed16()?);
                let (angle, distance) = (r.fixed16()?, r.fixed16()?);
                let strength = r.fixed8()?;
                let f = r.u8()?;
                Filter::DropShadow {
                    color,
                    blur_x,
                    blur_y,
                    angle,
                    distance,
                    strength,
                    inner: f & 0x80 != 0,
                    knockout: f & 0x40 != 0,
                    composite_source: f & 0x20 != 0,
                    passes: f & 0x1f,
                }
            }
            1 => {
                let (blur_x, blur_y) = (r.fixed16()?, r.fixed16()?);
                let f = r.u8()?;
                Filter::Blur {
                    blur_x,
                    blur_y,
                    passes: f >> 3,
                }
            }
            2 => {
                let color = Rgba::read(r)?;
                let (blur_x, blur_y) = (r.fixed16()?, r.fixed16()?);
                let strength = r.fixed8()?;
                let f = r.u8()?;
                Filter::Glow {
                    color,
                    blur_x,
                    blur_y,
                    strength,
                    inner: f & 0x80 != 0,
                    knockout: f & 0x40 != 0,
                    composite_source: f & 0x20 != 0,
                    passes: f & 0x1f,
                }
            }
            3 => {
                let shadow = Rgba::read(r)?;
                let highlight = Rgba::read(r)?;
                let (blur_x, blur_y) = (r.fixed16()?, r.fixed16()?);
                let (angle, distance) = (r.fixed16()?, r.fixed16()?);
                let strength = r.fixed8()?;
                let f = r.u8()?;
                Filter::Bevel {
                    shadow,
                    highlight,
                    blur_x,
                    blur_y,
                    angle,
                    distance,
                    strength,
                    inner: f & 0x80 != 0,
                    knockout: f & 0x40 != 0,
                    composite_source: f & 0x20 != 0,
                    on_top: f & 0x10 != 0,
                    passes: f & 0x0f,
                }
            }
            4 | 7 => {
                let n = r.u8()? as usize;
                let stops = read_stops(r, n)?;
                let (blur_x, blur_y) = (r.fixed16()?, r.fixed16()?);
                let (angle, distance) = (r.fixed16()?, r.fixed16()?);
                let strength = r.fixed8()?;
                let f = r.u8()?;
                let (inner, knockout, composite_source, on_top, passes) = (
                    f & 0x80 != 0,
                    f & 0x40 != 0,
                    f & 0x20 != 0,
                    f & 0x10 != 0,
                    f & 0x0f,
                );
                if id == 4 {
                    Filter::GradientGlow {
                        stops,
                        blur_x,
                        blur_y,
                        angle,
                        distance,
                        strength,
                        inner,
                        knockout,
                        composite_source,
                        on_top,
                        passes,
                    }
                } else {
                    Filter::GradientBevel {
                        stops,
                        blur_x,
                        blur_y,
                        angle,
                        distance,
                        strength,
                        inner,
                        knockout,
                        composite_source,
                        on_top,
                        passes,
                    }
                }
            }
            5 => {
                let matrix_x = r.u8()?;
                let matrix_y = r.u8()?;
                let divisor = r.f32()?;
                let bias = r.f32()?;
                let count = matrix_x as usize * matrix_y as usize;
                let mut matrix = Vec::with_capacity(count);
                for _ in 0..count {
                    matrix.push(r.f32()?);
                }
                let default_color = Rgba::read(r)?;
                let f = r.u8()?;
                Filter::Convolution {
                    matrix_x,
                    matrix_y,
                    divisor,
                    bias,
                    matrix,
                    default_color,
                    clamp: f & 0x02 != 0,
                    preserve_alpha: f & 0x01 != 0,
                }
            }
            6 => {
                let mut matrix = [0f32; 20];
                for v in matrix.iter_mut() {
                    *v = r.f32()?;
                }
                Filter::ColorMatrix { matrix }
            }
            other => {
                return Err(SwfError::Unknown {
                    what: "filter",
                    value: other as u32,
                });
            }
        })
    }
}

/// SOUNDINFO: how a StartSound or a button state plays an event sound.
///
/// Task 5 stub: holds every field of the record so DefineButtonSound reads
/// it completely; Task 7 replaces it with the final struct.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SoundInfo {
    pub stop: bool,
    pub no_multiple: bool,
    pub in_point: Option<u32>,
    pub out_point: Option<u32>,
    pub loops: Option<u16>,
    /// (position in 44 kHz samples, left level, right level).
    pub envelope: Vec<(u32, u16, u16)>,
}

impl SoundInfo {
    pub fn read(r: &mut Reader) -> Result<SoundInfo> {
        let flags = r.u8()?;
        let in_point = if flags & 0x01 != 0 { Some(r.u32()?) } else { None };
        let out_point = if flags & 0x02 != 0 { Some(r.u32()?) } else { None };
        let loops = if flags & 0x04 != 0 { Some(r.u16()?) } else { None };
        let mut envelope = Vec::new();
        if flags & 0x08 != 0 {
            let count = r.u8()?;
            for _ in 0..count {
                envelope.push((r.u32()?, r.u16()?, r.u16()?));
            }
        }
        Ok(SoundInfo {
            stop: flags & 0x20 != 0,
            no_multiple: flags & 0x10 != 0,
            in_point,
            out_point,
            loops,
            envelope,
        })
    }
}

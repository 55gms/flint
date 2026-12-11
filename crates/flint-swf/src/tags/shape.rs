//! Shape tags (SWF 19, chapter 6) and morph shapes (chapter 7):
//! DefineShape 1 to 4, DefineMorphShape 1 and 2, their fill and line styles
//! and the shape records. `read_shape_records` is shared with font glyphs.
//!
//! Style indices in `ShapeRecord::StyleChange` are kept raw: they are
//! 1-based into the style list in force, and a `new_styles` record replaces
//! that list. Resolving them is the renderer's job.

use crate::error::{Result, SwfError};
use crate::read::Reader;
use crate::tag::Tag;
use crate::types::{Gradient, Matrix, Rect, Rgba, Twips};

/// DefineShape (version 1), DefineShape2 (2), DefineShape3 (3) and
/// DefineShape4 (4).
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// 1 to 4.
    pub version: u8,
    pub id: u16,
    pub bounds: Rect,
    /// DefineShape4 only: the bounds without stroke widths.
    pub edge_bounds: Option<Rect>,
    /// DefineShape4's flag byte as stored (`SHAPE_FLAG_*`); 0 for 1 to 3.
    pub flags: u8,
    pub styles: ShapeStyles,
    pub records: Vec<ShapeRecord>,
}

/// DefineShape4 flag: fills use the non-zero winding rule.
pub const SHAPE_FLAG_FILL_WINDING_RULE: u8 = 0x04;
/// DefineShape4 flag: the shape has at least one non-scaling stroke.
pub const SHAPE_FLAG_NON_SCALING_STROKES: u8 = 0x02;
/// DefineShape4 flag: the shape has at least one scaling stroke.
pub const SHAPE_FLAG_SCALING_STROKES: u8 = 0x01;

/// A fill style list and a line style list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShapeStyles {
    pub fills: Vec<FillStyle>,
    pub lines: Vec<LineStyle>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FillStyle {
    /// 0x00.
    Solid(Rgba),
    /// 0x10.
    Linear(Matrix, Gradient),
    /// 0x12.
    Radial(Matrix, Gradient),
    /// 0x13; the gradient's `focal` is set.
    Focal(Matrix, Gradient),
    /// 0x40 to 0x43. `id` 0xFFFF means no bitmap.
    Bitmap {
        id: u16,
        matrix: Matrix,
        smoothed: bool,
        repeating: bool,
    },
}

/// LINESTYLE (DefineShape 1 to 3) or LINESTYLE2 (DefineShape4). Caps and
/// join are 0 round, 1 none, 2 square (caps) or 0 round, 1 bevel, 2 miter
/// (join); LINESTYLE has no such fields and reads as all 0.
#[derive(Debug, Clone, PartialEq)]
pub struct LineStyle {
    /// Twips.
    pub width: u16,
    /// Alpha 255 for RGB styles; transparent black when `fill` is set.
    pub color: Rgba,
    pub start_cap: u8,
    pub end_cap: u8,
    pub join: u8,
    /// Miter limit factor (8.8 fixed) when `join` is 2.
    pub miter: Option<f32>,
    /// LINESTYLE2 with HasFillFlag: the stroke is painted with this fill.
    pub fill: Option<FillStyle>,
    /// LINESTYLE2's 16 flag bits in spec order, first byte high (`LINE_*`);
    /// 0 for LINESTYLE.
    pub flags: u16,
}

pub const LINE_HAS_FILL: u16 = 0x0800;
pub const LINE_NO_HSCALE: u16 = 0x0400;
pub const LINE_NO_VSCALE: u16 = 0x0200;
pub const LINE_PIXEL_HINTING: u16 = 0x0100;
pub const LINE_NO_CLOSE: u16 = 0x0004;

#[derive(Debug, Clone, PartialEq)]
pub enum ShapeRecord {
    /// Fill and line indices are raw (1-based, 0 = none) into the current
    /// style lists; `new_styles` replaces those lists first.
    StyleChange {
        move_to: Option<(Twips, Twips)>,
        fill0: Option<u32>,
        fill1: Option<u32>,
        line: Option<u32>,
        new_styles: Option<ShapeStyles>,
    },
    StraightEdge {
        dx: Twips,
        dy: Twips,
    },
    /// Control point delta, then anchor delta (from the control point).
    CurvedEdge {
        cx: Twips,
        cy: Twips,
        ax: Twips,
        ay: Twips,
    },
}

/// DefineMorphShape (version 1) and DefineMorphShape2 (2). Styles are
/// (start, end) pairs; caps, join, miter and flags of a line pair are the
/// same on both sides.
#[derive(Debug, Clone, PartialEq)]
pub struct MorphShape {
    /// 1 or 2.
    pub version: u8,
    pub id: u16,
    pub start_bounds: Rect,
    pub end_bounds: Rect,
    /// DefineMorphShape2 only.
    pub start_edge_bounds: Option<Rect>,
    pub end_edge_bounds: Option<Rect>,
    /// DefineMorphShape2's flag byte as stored (`SHAPE_FLAG_NON_SCALING_STROKES`,
    /// `SHAPE_FLAG_SCALING_STROKES`); 0 for version 1.
    pub flags: u8,
    pub fills: Vec<(FillStyle, FillStyle)>,
    pub lines: Vec<(LineStyle, LineStyle)>,
    pub start: Vec<ShapeRecord>,
    /// Read from the EndEdges offset; only moves and edges in practice.
    pub end: Vec<ShapeRecord>,
}

// ---------------------------------------------------------------------------
// DefineShape

/// DefineShape (2), DefineShape2 (22), DefineShape3 (32), DefineShape4 (83).
pub(crate) fn define_shape<'a>(r: &mut Reader<'a>, version: u8) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let bounds = Rect::read(r)?;
    let (edge_bounds, flags) = if version >= 4 {
        (Some(Rect::read(r)?), r.u8()?)
    } else {
        (None, 0)
    };
    let styles = read_styles(r, version)?;
    let (fill_bits, line_bits) = read_bit_counts(r)?;
    let records = read_shape_records(r, version, fill_bits, line_bits)?;
    Ok(Tag::DefineShape(Shape {
        version,
        id,
        bounds,
        edge_bounds,
        flags,
        styles,
        records,
    }))
}

/// NumFillBits and NumLineBits, 4 bits each in one byte.
fn read_bit_counts(r: &mut Reader) -> Result<(u32, u32)> {
    let b = r.u8()?;
    Ok(((b >> 4) as u32, (b & 0x0f) as u32))
}

/// A style count: a byte, with 0xFF meaning a u16 follows (when `extended`).
fn read_count(r: &mut Reader, extended: bool) -> Result<usize> {
    let n = r.u8()?;
    if n == 0xff && extended {
        Ok(r.u16()? as usize)
    } else {
        Ok(n as usize)
    }
}

/// FILLSTYLEARRAY then LINESTYLEARRAY.
fn read_styles(r: &mut Reader, version: u8) -> Result<ShapeStyles> {
    let n = read_count(r, version >= 2)?;
    let mut fills = Vec::new();
    for _ in 0..n {
        fills.push(read_fill_style(r, version)?);
    }
    let n = read_count(r, version >= 2)?;
    let mut lines = Vec::new();
    for _ in 0..n {
        lines.push(read_line_style(r, version)?);
    }
    Ok(ShapeStyles { fills, lines })
}

fn read_color(r: &mut Reader, version: u8) -> Result<Rgba> {
    if version >= 3 {
        Rgba::read(r)
    } else {
        Rgba::read_rgb(r)
    }
}

fn bitmap_fill(id: u16, matrix: Matrix, kind: u8) -> FillStyle {
    FillStyle::Bitmap {
        id,
        matrix,
        smoothed: kind & 0x02 == 0,
        repeating: kind & 0x01 == 0,
    }
}

/// FILLSTYLE. RGB colours for shape versions 1 and 2, RGBA after.
fn read_fill_style(r: &mut Reader, version: u8) -> Result<FillStyle> {
    let kind = r.u8()?;
    let rgba = version >= 3;
    Ok(match kind {
        0x00 => FillStyle::Solid(read_color(r, version)?),
        0x10 => {
            let m = Matrix::read(r)?;
            FillStyle::Linear(m, Gradient::read(r, rgba, false)?)
        }
        0x12 => {
            let m = Matrix::read(r)?;
            FillStyle::Radial(m, Gradient::read(r, rgba, false)?)
        }
        0x13 => {
            let m = Matrix::read(r)?;
            FillStyle::Focal(m, Gradient::read(r, rgba, true)?)
        }
        0x40..=0x43 => {
            let id = r.u16()?;
            bitmap_fill(id, Matrix::read(r)?, kind)
        }
        v => {
            return Err(SwfError::Unknown {
                what: "fill style type",
                value: v as u32,
            });
        }
    })
}

/// LINESTYLE2's flag bytes, split into (flags, start cap, join, end cap).
fn line_flags(r: &mut Reader) -> Result<(u16, u8, u8, u8)> {
    let b0 = r.u8()?;
    let b1 = r.u8()?;
    let flags = (b0 as u16) << 8 | b1 as u16;
    Ok((flags, b0 >> 6, (b0 >> 4) & 3, b1 & 3))
}

/// LINESTYLE (versions 1 to 3) or LINESTYLE2 (version 4).
fn read_line_style(r: &mut Reader, version: u8) -> Result<LineStyle> {
    let width = r.u16()?;
    if version < 4 {
        return Ok(LineStyle {
            width,
            color: read_color(r, version)?,
            start_cap: 0,
            end_cap: 0,
            join: 0,
            miter: None,
            fill: None,
            flags: 0,
        });
    }
    let (flags, start_cap, join, end_cap) = line_flags(r)?;
    let miter = if join == 2 { Some(r.fixed8()?) } else { None };
    let (color, fill) = if flags & LINE_HAS_FILL != 0 {
        (Rgba::default(), Some(read_fill_style(r, version)?))
    } else {
        (Rgba::read(r)?, None)
    };
    Ok(LineStyle {
        width,
        color,
        start_cap,
        end_cap,
        join,
        miter,
        fill,
        flags,
    })
}

// ---------------------------------------------------------------------------
// Shape records

/// Reads SHAPERECORDs up to and including the EndShapeRecord, leaving `r`
/// at the next byte boundary. `version` is the DefineShape version (1 to 4;
/// use 1 for font glyphs and morph edges): StateNewStyles is honoured only
/// for 2 and up, and new styles use that version's style layout.
/// `fill_bits` and `line_bits` are the starting NumFillBits/NumLineBits
/// (glyphs: 1 and 0); new styles replace them.
pub fn read_shape_records(
    r: &mut Reader,
    version: u8,
    mut fill_bits: u32,
    mut line_bits: u32,
) -> Result<Vec<ShapeRecord>> {
    let mut out = Vec::new();
    loop {
        // Bit fields run until the end record or a record with new styles,
        // whose style arrays start at the next byte boundary.
        let pending = {
            let mut b = r.bits();
            loop {
                if b.flag()? {
                    // Edge record.
                    let straight = b.flag()?;
                    let n = b.ubits(4)? + 2;
                    if straight {
                        let (dx, dy) = if b.flag()? {
                            (b.sbits(n)?, b.sbits(n)?)
                        } else if b.flag()? {
                            (0, b.sbits(n)?)
                        } else {
                            (b.sbits(n)?, 0)
                        };
                        out.push(ShapeRecord::StraightEdge { dx, dy });
                    } else {
                        out.push(ShapeRecord::CurvedEdge {
                            cx: b.sbits(n)?,
                            cy: b.sbits(n)?,
                            ax: b.sbits(n)?,
                            ay: b.sbits(n)?,
                        });
                    }
                    continue;
                }
                let flags = b.ubits(5)?;
                if flags == 0 {
                    break None;
                }
                let move_to = if flags & 0x01 != 0 {
                    let n = b.ubits(5)?;
                    Some((b.sbits(n)?, b.sbits(n)?))
                } else {
                    None
                };
                let fill0 = if flags & 0x02 != 0 { Some(b.ubits(fill_bits)?) } else { None };
                let fill1 = if flags & 0x04 != 0 { Some(b.ubits(fill_bits)?) } else { None };
                let line = if flags & 0x08 != 0 { Some(b.ubits(line_bits)?) } else { None };
                let rec = ShapeRecord::StyleChange {
                    move_to,
                    fill0,
                    fill1,
                    line,
                    new_styles: None,
                };
                if flags & 0x10 != 0 && version >= 2 {
                    break Some(rec);
                }
                out.push(rec);
            }
        };
        let Some(mut rec) = pending else {
            return Ok(out);
        };
        let styles = read_styles(r, version)?;
        (fill_bits, line_bits) = read_bit_counts(r)?;
        if let ShapeRecord::StyleChange { new_styles, .. } = &mut rec {
            *new_styles = Some(styles);
        }
        out.push(rec);
    }
}

/// SHAPE: NumFillBits/NumLineBits, then shape records (no style arrays).
/// Used by morph edges and font glyphs.
pub fn read_shape(r: &mut Reader, version: u8) -> Result<Vec<ShapeRecord>> {
    let (fill_bits, line_bits) = read_bit_counts(r)?;
    read_shape_records(r, version, fill_bits, line_bits)
}

// ---------------------------------------------------------------------------
// DefineMorphShape

/// DefineMorphShape (46, version 1) and DefineMorphShape2 (84, version 2).
pub(crate) fn define_morph_shape<'a>(r: &mut Reader<'a>, version: u8) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let start_bounds = Rect::read(r)?;
    let end_bounds = Rect::read(r)?;
    let (start_edge_bounds, end_edge_bounds, flags) = if version >= 2 {
        (Some(Rect::read(r)?), Some(Rect::read(r)?), r.u8()?)
    } else {
        (None, None, 0)
    };
    let offset = r.u32()? as usize;
    // EndEdges starts `offset` bytes after the Offset field.
    let mut end_r = r.clone();
    let end_at_offset = offset != 0 && end_r.skip(offset).is_ok();

    let n = read_count(r, true)?;
    let mut fills = Vec::new();
    for _ in 0..n {
        fills.push(read_morph_fill_style(r)?);
    }
    let n = read_count(r, true)?;
    let mut lines = Vec::new();
    for _ in 0..n {
        lines.push(read_morph_line_style(r, version)?);
    }
    // Morph edges carry no new styles: their styles are the morph lists.
    let start = read_shape(r, 1)?;
    let end = if end_at_offset {
        let end = read_shape(&mut end_r, 1)?;
        *r = end_r;
        end
    } else {
        read_shape(r, 1)?
    };
    Ok(Tag::DefineMorphShape(MorphShape {
        version,
        id,
        start_bounds,
        end_bounds,
        start_edge_bounds,
        end_edge_bounds,
        flags,
        fills,
        lines,
        start,
        end,
    }))
}

/// MORPHGRADIENT (and the focal points after it for type 0x13).
fn read_morph_gradient(r: &mut Reader, focal: bool) -> Result<(Gradient, Gradient)> {
    let flags = r.u8()?;
    let count = (flags & 0x0f) as usize;
    let mut start = Vec::with_capacity(count);
    let mut end = Vec::with_capacity(count);
    for _ in 0..count {
        start.push((r.u8()?, Rgba::read(r)?));
        end.push((r.u8()?, Rgba::read(r)?));
    }
    let (f0, f1) = if focal {
        (Some(r.fixed8()?), Some(r.fixed8()?))
    } else {
        (None, None)
    };
    let g = |records, focal| Gradient {
        spread: flags >> 6,
        interpolation: (flags >> 4) & 3,
        records,
        focal,
    };
    Ok((g(start, f0), g(end, f1)))
}

/// MORPHFILLSTYLE as a (start, end) pair. Colours are always RGBA.
fn read_morph_fill_style(r: &mut Reader) -> Result<(FillStyle, FillStyle)> {
    let kind = r.u8()?;
    Ok(match kind {
        0x00 => (
            FillStyle::Solid(Rgba::read(r)?),
            FillStyle::Solid(Rgba::read(r)?),
        ),
        0x10 | 0x12 | 0x13 => {
            let m0 = Matrix::read(r)?;
            let m1 = Matrix::read(r)?;
            let (g0, g1) = read_morph_gradient(r, kind == 0x13)?;
            match kind {
                0x10 => (FillStyle::Linear(m0, g0), FillStyle::Linear(m1, g1)),
                0x12 => (FillStyle::Radial(m0, g0), FillStyle::Radial(m1, g1)),
                _ => (FillStyle::Focal(m0, g0), FillStyle::Focal(m1, g1)),
            }
        }
        0x40..=0x43 => {
            let id = r.u16()?;
            let m0 = Matrix::read(r)?;
            let m1 = Matrix::read(r)?;
            (bitmap_fill(id, m0, kind), bitmap_fill(id, m1, kind))
        }
        v => {
            return Err(SwfError::Unknown {
                what: "morph fill style type",
                value: v as u32,
            });
        }
    })
}

/// MORPHLINESTYLE (version 1) or MORPHLINESTYLE2 (version 2) as a
/// (start, end) pair.
fn read_morph_line_style(r: &mut Reader, version: u8) -> Result<(LineStyle, LineStyle)> {
    let start_width = r.u16()?;
    let end_width = r.u16()?;
    let plain = |width, color| LineStyle {
        width,
        color,
        start_cap: 0,
        end_cap: 0,
        join: 0,
        miter: None,
        fill: None,
        flags: 0,
    };
    if version < 2 {
        let c0 = Rgba::read(r)?;
        let c1 = Rgba::read(r)?;
        return Ok((plain(start_width, c0), plain(end_width, c1)));
    }
    let (flags, start_cap, join, end_cap) = line_flags(r)?;
    let miter = if join == 2 { Some(r.fixed8()?) } else { None };
    let ((c0, f0), (c1, f1)) = if flags & LINE_HAS_FILL != 0 {
        let (f0, f1) = read_morph_fill_style(r)?;
        ((Rgba::default(), Some(f0)), (Rgba::default(), Some(f1)))
    } else {
        ((Rgba::read(r)?, None), (Rgba::read(r)?, None))
    };
    let line = |width, color, fill| LineStyle {
        width,
        color,
        start_cap,
        end_cap,
        join,
        miter,
        fill,
        flags,
    };
    Ok((line(start_width, c0, f0), line(end_width, c1, f1)))
}

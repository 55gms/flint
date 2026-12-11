//! Font and text tags (SWF 19, chapters 10 and 11): DefineFont 1 to 4,
//! DefineFontInfo 1 and 2, DefineFontAlignZones, DefineFontName,
//! DefineText 1 and 2, DefineEditText and CSMTextSettings.

use crate::error::Result;
use crate::read::{Reader, SwfStr};
use crate::tag::Tag;
use crate::tags::shape::{ShapeRecord, read_shape};
use crate::types::{Matrix, Rect, Rgba};

/// DefineFont (version 1), DefineFont2 (2), DefineFont3 (3) and
/// DefineFont4 (4).
///
/// DefineFont3 glyphs use a 20x finer EM square (1024 * 20 units) than
/// DefineFont 1 and 2; glyph coordinates, advances, bounds and layout
/// metrics are stored raw, so a DefineFont3 glyph must be scaled by 1/20
/// to match the others.
#[derive(Debug, Clone, PartialEq)]
pub struct Font<'a> {
    pub version: u8,
    pub id: u16,
    /// DefineFont2+ (trailing NUL removed). DefineFont1 names come from
    /// DefineFontInfo.
    pub name: Option<SwfStr<'a>>,
    /// DefineFont2/3 flag byte (`FONT_*`); DefineFont4's flag byte
    /// (`FONT4_*`); 0 for DefineFont1.
    pub flags: u8,
    /// DefineFont2/3 LanguageCode; 0 otherwise.
    pub language: u8,
    /// Empty for a device font (and for DefineFont4).
    pub glyphs: Vec<Glyph>,
    pub ascent: Option<i16>,
    pub descent: Option<i16>,
    pub leading: Option<i16>,
    /// (code 1, code 2, adjustment).
    pub kerning: Vec<(u16, u16, i16)>,
    /// DefineFont4: the CFF/OpenType font data (possibly empty).
    pub cff: Option<&'a [u8]>,
}

pub const FONT_HAS_LAYOUT: u8 = 0x80;
pub const FONT_SHIFT_JIS: u8 = 0x40;
pub const FONT_SMALL_TEXT: u8 = 0x20;
pub const FONT_ANSI: u8 = 0x10;
pub const FONT_WIDE_OFFSETS: u8 = 0x08;
pub const FONT_WIDE_CODES: u8 = 0x04;
pub const FONT_ITALIC: u8 = 0x02;
pub const FONT_BOLD: u8 = 0x01;
pub const FONT4_HAS_FONT_DATA: u8 = 0x04;

#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    /// The glyph outline (SHAPE, normally 1 fill bit and 0 line bits).
    pub records: Vec<ShapeRecord>,
    /// Character code; 0 for DefineFont1 (its codes are in DefineFontInfo).
    pub code: u16,
    /// From the layout tables, when present.
    pub advance: Option<i16>,
    pub bounds: Option<Rect>,
}

/// DefineText (version 1, RGB colours) and DefineText2 (2, RGBA).
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub version: u8,
    pub id: u16,
    pub bounds: Rect,
    pub matrix: Matrix,
    pub records: Vec<TextRecord>,
}

/// One TEXTRECORD; fields not set by the record are `None` (they keep the
/// previous record's values).
#[derive(Debug, Clone, PartialEq)]
pub struct TextRecord {
    pub font: Option<u16>,
    pub color: Option<Rgba>,
    pub x: Option<i16>,
    pub y: Option<i16>,
    pub height: Option<u16>,
    /// (glyph index, advance).
    pub glyphs: Vec<(u32, i32)>,
}

/// DefineEditText (37).
#[derive(Debug, Clone, PartialEq)]
pub struct EditText<'a> {
    pub id: u16,
    pub bounds: Rect,
    /// The two flag bytes, first byte high (`EDIT_*`).
    pub flags: u16,
    pub font_id: Option<u16>,
    pub font_class: Option<SwfStr<'a>>,
    pub height: Option<u16>,
    pub color: Option<Rgba>,
    pub max_length: Option<u16>,
    pub layout: Option<TextLayout>,
    pub variable_name: SwfStr<'a>,
    pub initial_text: Option<SwfStr<'a>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextLayout {
    /// 0 left, 1 right, 2 center, 3 justify.
    pub align: u8,
    pub left_margin: u16,
    pub right_margin: u16,
    pub indent: u16,
    pub leading: i16,
}

pub const EDIT_HAS_TEXT: u16 = 0x8000;
pub const EDIT_WORD_WRAP: u16 = 0x4000;
pub const EDIT_MULTILINE: u16 = 0x2000;
pub const EDIT_PASSWORD: u16 = 0x1000;
pub const EDIT_READ_ONLY: u16 = 0x0800;
pub const EDIT_HAS_TEXT_COLOR: u16 = 0x0400;
pub const EDIT_HAS_MAX_LENGTH: u16 = 0x0200;
pub const EDIT_HAS_FONT: u16 = 0x0100;
pub const EDIT_HAS_FONT_CLASS: u16 = 0x0080;
pub const EDIT_AUTO_SIZE: u16 = 0x0040;
pub const EDIT_HAS_LAYOUT: u16 = 0x0020;
pub const EDIT_NO_SELECT: u16 = 0x0010;
pub const EDIT_BORDER: u16 = 0x0008;
pub const EDIT_WAS_STATIC: u16 = 0x0004;
pub const EDIT_HTML: u16 = 0x0002;
pub const EDIT_USE_OUTLINES: u16 = 0x0001;

/// A name stored with a length prefix, without its trailing NULs.
fn sized_name<'a>(r: &mut Reader<'a>) -> Result<SwfStr<'a>> {
    let n = r.u8()? as usize;
    let mut s = r.bytes(n)?;
    while let [rest @ .., 0] = s {
        s = rest;
    }
    Ok(SwfStr(s))
}

/// Reads the glyph shapes of a font whose offset table starts at `base`.
/// Offsets are relative to `base`. Returns the shapes and leaves `r` at
/// the furthest byte any glyph reached (at least where it already was).
fn glyph_shapes<'a>(
    r: &mut Reader<'a>,
    base: &Reader<'a>,
    offsets: &[usize],
) -> Result<Vec<Vec<ShapeRecord>>> {
    let mut out = Vec::new();
    for &off in offsets {
        let mut g = base.clone();
        g.skip(off)?;
        out.push(read_shape(&mut g, 1)?);
        if g.pos() > r.pos() {
            *r = g;
        }
    }
    Ok(out)
}

/// DefineFont (10): id, a u16 offset table (its first entry gives the glyph
/// count) and the glyph shapes.
pub(crate) fn define_font<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let mut glyphs = Vec::new();
    if r.remaining() > 0 {
        let base = r.clone();
        let first = r.u16()? as usize;
        let mut offsets = Vec::new();
        if first >= 2 {
            offsets.push(first);
            for _ in 1..first / 2 {
                offsets.push(r.u16()? as usize);
            }
        }
        for records in glyph_shapes(r, &base, &offsets)? {
            glyphs.push(Glyph {
                records,
                code: 0,
                advance: None,
                bounds: None,
            });
        }
    }
    Ok(Tag::DefineFont(Font {
        version: 1,
        id,
        name: None,
        flags: 0,
        language: 0,
        glyphs,
        ascent: None,
        descent: None,
        leading: None,
        kerning: Vec::new(),
        cff: None,
    }))
}

/// DefineFont2 (48, version 2) and DefineFont3 (75, version 3).
pub(crate) fn define_font_2_3<'a>(r: &mut Reader<'a>, version: u8) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let flags = r.u8()?;
    let language = r.u8()?;
    let name = sized_name(r)?;
    let count = r.u16()? as usize;
    let wide_offsets = flags & FONT_WIDE_OFFSETS != 0;
    let wide_codes = flags & FONT_WIDE_CODES != 0;
    let offset = |r: &mut Reader<'a>| -> Result<usize> {
        if wide_offsets {
            Ok(r.u32()? as usize)
        } else {
            Ok(r.u16()? as usize)
        }
    };

    let base = r.clone();
    let mut offsets = Vec::new();
    for _ in 0..count {
        offsets.push(offset(r)?);
    }
    // A font with no glyphs may end here; otherwise CodeTableOffset
    // follows the offsets.
    let code_table = if count > 0 || r.remaining() > 0 {
        Some(offset(r)?)
    } else {
        None
    };
    let shapes = glyph_shapes(r, &base, &offsets)?;
    if let Some(off) = code_table {
        if count > 0 {
            let mut c = base.clone();
            c.skip(off)?;
            *r = c;
        }
    }
    let mut glyphs = Vec::new();
    for records in shapes {
        let code = if wide_codes { r.u16()? } else { r.u8()? as u16 };
        glyphs.push(Glyph {
            records,
            code,
            advance: None,
            bounds: None,
        });
    }

    let (mut ascent, mut descent, mut leading) = (None, None, None);
    let mut kerning = Vec::new();
    if flags & FONT_HAS_LAYOUT != 0 {
        ascent = Some(r.i16()?);
        descent = Some(r.i16()?);
        leading = Some(r.i16()?);
        for g in glyphs.iter_mut() {
            g.advance = Some(r.i16()?);
        }
        for g in glyphs.iter_mut() {
            g.bounds = Some(Rect::read(r)?);
        }
        let n = r.u16()?;
        for _ in 0..n {
            let (a, b) = if wide_codes {
                (r.u16()?, r.u16()?)
            } else {
                (r.u8()? as u16, r.u8()? as u16)
            };
            kerning.push((a, b, r.i16()?));
        }
    }
    Ok(Tag::DefineFont(Font {
        version,
        id,
        name: Some(name),
        flags,
        language,
        glyphs,
        ascent,
        descent,
        leading,
        kerning,
        cff: None,
    }))
}

/// DefineFont4 (91): id, flags, name, CFF font data.
pub(crate) fn define_font_4<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let flags = r.u8()?;
    let name = r.str()?;
    Ok(Tag::DefineFont(Font {
        version: 4,
        id,
        name: Some(name),
        flags,
        language: 0,
        glyphs: Vec::new(),
        ascent: None,
        descent: None,
        leading: None,
        kerning: Vec::new(),
        cff: Some(r.rest()),
    }))
}

/// DefineFontInfo (13, version 1) and DefineFontInfo2 (62, version 2).
/// `flags` is the raw flag byte (WideCodes is 0x01).
pub(crate) fn define_font_info<'a>(r: &mut Reader<'a>, version: u8) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let name = sized_name(r)?;
    let flags = r.u8()?;
    let language = if version >= 2 { Some(r.u8()?) } else { None };
    let mut codes = Vec::new();
    if flags & 0x01 != 0 {
        while r.remaining() >= 2 {
            codes.push(r.u16()?);
        }
    } else {
        while r.remaining() > 0 {
            codes.push(r.u8()? as u16);
        }
    }
    Ok(Tag::DefineFontInfo {
        version,
        id,
        name,
        flags,
        language,
        codes,
    })
}

/// IEEE half float.
fn f16(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let frac = (bits & 0x3ff) as f32;
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 => {
            if frac == 0.0 {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        e => (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
    }
}

/// DefineFontAlignZones (73): one ZONERECORD per glyph to the end of the
/// tag. Each zone is (alignment coordinate, range); the mask byte is
/// dropped. Records with fewer than two zones are padded with zeros.
pub(crate) fn define_font_align_zones<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let thickness = r.u8()? >> 6;
    let mut zones = Vec::new();
    while r.remaining() > 0 {
        let n = r.u8()?;
        let mut z = [(0.0, 0.0); 2];
        for i in 0..n as usize {
            let v = (f16(r.u16()?), f16(r.u16()?));
            if let Some(slot) = z.get_mut(i) {
                *slot = v;
            }
        }
        r.u8()?;
        zones.push(z);
    }
    Ok(Tag::DefineFontAlignZones {
        id,
        thickness,
        zones,
    })
}

/// DefineFontName (88).
pub(crate) fn define_font_name<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    Ok(Tag::DefineFontName {
        id: r.u16()?,
        name: r.str()?,
        copyright: r.str()?,
    })
}

/// DefineText (11, version 1) and DefineText2 (33, version 2).
pub(crate) fn define_text<'a>(r: &mut Reader<'a>, version: u8) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let bounds = Rect::read(r)?;
    let matrix = Matrix::read(r)?;
    let glyph_bits = r.u8()? as u32;
    let advance_bits = r.u8()? as u32;
    let mut records = Vec::new();
    loop {
        let flags = r.u8()?;
        if flags == 0 {
            break;
        }
        let font = if flags & 0x08 != 0 { Some(r.u16()?) } else { None };
        let color = if flags & 0x04 != 0 {
            Some(if version >= 2 {
                Rgba::read(r)?
            } else {
                Rgba::read_rgb(r)?
            })
        } else {
            None
        };
        let x = if flags & 0x01 != 0 { Some(r.i16()?) } else { None };
        let y = if flags & 0x02 != 0 { Some(r.i16()?) } else { None };
        let height = if font.is_some() { Some(r.u16()?) } else { None };
        let count = r.u8()?;
        let mut glyphs = Vec::new();
        let mut b = r.bits();
        for _ in 0..count {
            glyphs.push((b.ubits(glyph_bits)?, b.sbits(advance_bits)?));
        }
        records.push(TextRecord {
            font,
            color,
            x,
            y,
            height,
            glyphs,
        });
    }
    Ok(Tag::DefineText(Text {
        version,
        id,
        bounds,
        matrix,
        records,
    }))
}

/// DefineEditText (37).
pub(crate) fn define_edit_text<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let bounds = Rect::read(r)?;
    let flags = r.u16()?.swap_bytes();
    let font_id = if flags & EDIT_HAS_FONT != 0 { Some(r.u16()?) } else { None };
    let font_class = if flags & EDIT_HAS_FONT_CLASS != 0 { Some(r.str()?) } else { None };
    let height = if flags & (EDIT_HAS_FONT | EDIT_HAS_FONT_CLASS) != 0 {
        Some(r.u16()?)
    } else {
        None
    };
    let color = if flags & EDIT_HAS_TEXT_COLOR != 0 { Some(Rgba::read(r)?) } else { None };
    let max_length = if flags & EDIT_HAS_MAX_LENGTH != 0 { Some(r.u16()?) } else { None };
    let layout = if flags & EDIT_HAS_LAYOUT != 0 {
        Some(TextLayout {
            align: r.u8()?,
            left_margin: r.u16()?,
            right_margin: r.u16()?,
            indent: r.u16()?,
            leading: r.i16()?,
        })
    } else {
        None
    };
    let variable_name = r.str()?;
    let initial_text = if flags & EDIT_HAS_TEXT != 0 { Some(r.str()?) } else { None };
    Ok(Tag::DefineEditText(EditText {
        id,
        bounds,
        flags,
        font_id,
        font_class,
        height,
        color,
        max_length,
        layout,
        variable_name,
        initial_text,
    }))
}

/// CSMTextSettings (74).
pub(crate) fn csm_text_settings<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let b = r.u8()?;
    let thickness = r.f32()?;
    let sharpness = r.f32()?;
    r.u8()?;
    Ok(Tag::CsmTextSettings {
        id,
        use_flash_type: b >> 6,
        grid_fit: (b >> 3) & 7,
        thickness,
        sharpness,
    })
}

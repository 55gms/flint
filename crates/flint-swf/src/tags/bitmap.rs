//! Bitmap tags (SWF 19, chapter 8): headers and raw bytes only. JPEG and
//! zlib data stay as slices; decoding them is a later stage.

use crate::error::Result;
use crate::read::Reader;
use crate::tag::Tag;

/// DefineBits (6): id, then JPEG data that needs the JPEGTables tag.
pub(crate) fn define_bits<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    Ok(Tag::DefineBits { id, jpeg: r.rest() })
}

/// DefineBitsJPEG2 (21): id, then a full JPEG (or, SWF 8+, PNG or GIF).
pub(crate) fn define_bits_jpeg2<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    Ok(Tag::DefineBitsJpeg2 { id, data: r.rest() })
}

/// DefineBitsJPEG3 (35) and DefineBitsJPEG4 (90, which adds the deblocking
/// filter parameter): id, AlphaDataOffset, image data, zlib alpha.
pub(crate) fn define_bits_jpeg3<'a>(r: &mut Reader<'a>, v4: bool) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let offset = r.u32()? as usize;
    let deblock = if v4 { Some(r.fixed8()?) } else { None };
    let data = r.bytes(offset)?;
    Ok(Tag::DefineBitsJpeg3 {
        id,
        data,
        alpha_zlib: r.rest(),
        deblock,
    })
}

/// DefineBitsLossless (20, version 1) and DefineBitsLossless2 (36,
/// version 2). Format 3 has a colour table; its size is stored here as the
/// number of entries (ColorTableSize + 1).
pub(crate) fn define_bits_lossless<'a>(r: &mut Reader<'a>, version: u8) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let format = r.u8()?;
    let width = r.u16()?;
    let height = r.u16()?;
    let palette_size = if format == 3 {
        Some(r.u8()? as u16 + 1)
    } else {
        None
    };
    Ok(Tag::DefineBitsLossless {
        version,
        id,
        format,
        width,
        height,
        palette_size,
        zlib_data: r.rest(),
    })
}

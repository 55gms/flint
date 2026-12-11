//! Display list tags (SWF 19, chapter 3): PlaceObject 1 to 4, RemoveObject 1
//! and 2, and the clip actions PlaceObject2+ can carry.

use crate::error::Result;
use crate::read::{Reader, SwfStr};
use crate::tag::Tag;
use crate::types::{BlendMode, ColorTransform, Filter, Matrix, Rgba};

/// What a PlaceObject does at its depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceAction {
    /// Put a new character (this id) at an empty depth.
    Place(u16),
    /// Change the character already at the depth.
    Modify,
    /// Swap the character at the depth for this id, keeping its state.
    Replace(u16),
}

/// PlaceObject (4), PlaceObject2 (26), PlaceObject3 (70) and PlaceObject4
/// (94). Fields a version cannot carry are `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceObject<'a> {
    /// 1 to 4.
    pub version: u8,
    pub depth: u16,
    pub action: PlaceAction,
    pub matrix: Option<Matrix>,
    pub color_transform: Option<ColorTransform>,
    pub ratio: Option<u16>,
    pub name: Option<SwfStr<'a>>,
    pub clip_depth: Option<u16>,
    pub class_name: Option<SwfStr<'a>>,
    pub filters: Option<Vec<Filter>>,
    pub blend_mode: Option<BlendMode>,
    pub cache_as_bitmap: Option<bool>,
    pub visible: Option<bool>,
    pub background: Option<Rgba>,
    pub clip_actions: Option<Vec<ClipAction<'a>>>,
    /// PlaceObject4 only: the AMF-encoded metadata after the PlaceObject3
    /// fields (empty slice when there is none).
    pub amf_data: Option<&'a [u8]>,
}

/// One CLIPACTIONRECORD.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipAction<'a> {
    /// CLIPEVENTFLAGS as a little-endian integer: 16 bits for SWF 5 and
    /// earlier, 32 bits after.
    pub events: u32,
    /// Present when the KeyPress event (0x0002_0000, SWF 6+) is set.
    pub key_code: Option<u8>,
    /// AVM1 action bytes.
    pub actions: &'a [u8],
}

/// ClipEventKeyPress in the 32-bit CLIPEVENTFLAGS.
pub const CLIP_EVENT_KEY_PRESS: u32 = 0x0002_0000;

/// PlaceObject (4): id, depth, matrix and an optional CXFORM filling the
/// rest of the tag.
pub(crate) fn place_object<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let depth = r.u16()?;
    let matrix = Matrix::read(r)?;
    let color_transform = if r.remaining() > 0 {
        Some(ColorTransform::read(r, false)?)
    } else {
        None
    };
    Ok(Tag::PlaceObject(PlaceObject {
        version: 1,
        depth,
        action: PlaceAction::Place(id),
        matrix: Some(matrix),
        color_transform,
        ratio: None,
        name: None,
        clip_depth: None,
        class_name: None,
        filters: None,
        blend_mode: None,
        cache_as_bitmap: None,
        visible: None,
        background: None,
        clip_actions: None,
        amf_data: None,
    }))
}

/// PlaceObject2 (version 2), PlaceObject3 (3) and PlaceObject4 (4).
pub(crate) fn place_object_2_3_4<'a>(r: &mut Reader<'a>, version: u8) -> Result<Tag<'a>> {
    let flags = r.u8()?;
    let flags3 = if version >= 3 { r.u8()? } else { 0 };
    let depth = r.u16()?;

    // PlaceObject3: the class name comes before the character id. SWF 19
    // also lists it for HasImage && HasCharacter, but Flash Player reads it
    // only when HasClassName is set.
    let class_name = if flags3 & 0x08 != 0 { Some(r.str()?) } else { None };

    let has_character = flags & 0x02 != 0;
    let is_move = flags & 0x01 != 0;
    let id = if has_character { Some(r.u16()?) } else { None };
    let action = match (is_move, id) {
        (false, Some(id)) => PlaceAction::Place(id),
        (true, Some(id)) => PlaceAction::Replace(id),
        // Neither flag set is not meaningful; treat it as a modify, which
        // is what a player does with a tag that names no character.
        (_, None) => PlaceAction::Modify,
    };

    let matrix = if flags & 0x04 != 0 { Some(Matrix::read(r)?) } else { None };
    let color_transform = if flags & 0x08 != 0 {
        Some(ColorTransform::read(r, true)?)
    } else {
        None
    };
    let ratio = if flags & 0x10 != 0 { Some(r.u16()?) } else { None };
    let name = if flags & 0x20 != 0 { Some(r.str()?) } else { None };
    let clip_depth = if flags & 0x40 != 0 { Some(r.u16()?) } else { None };

    let filters = if flags3 & 0x01 != 0 { Some(Filter::read_list(r)?) } else { None };
    // Unknown blend values play as Normal.
    let blend_mode = if flags3 & 0x02 != 0 {
        Some(BlendMode::from_u8(r.u8()?).unwrap_or_default())
    } else {
        None
    };
    // Some encoders set HasCacheAsBitmap and end the tag without its byte;
    // Flash Player accepts that as cached.
    let cache_as_bitmap = if flags3 & 0x04 != 0 {
        Some(if r.remaining() == 0 { true } else { r.u8()? != 0 })
    } else {
        None
    };
    let visible = if flags3 & 0x20 != 0 { Some(r.u8()? != 0) } else { None };
    let background = if flags3 & 0x40 != 0 { Some(Rgba::read(r)?) } else { None };

    let clip_actions = if flags & 0x80 != 0 { Some(clip_actions(r)?) } else { None };
    let amf_data = if version >= 4 { Some(r.rest()) } else { None };

    Ok(Tag::PlaceObject(PlaceObject {
        version,
        depth,
        action,
        matrix,
        color_transform,
        ratio,
        name,
        clip_depth,
        class_name,
        filters,
        blend_mode,
        cache_as_bitmap,
        visible,
        background,
        clip_actions,
        amf_data,
    }))
}

/// CLIPEVENTFLAGS: 16 bits up to SWF 5, 32 bits from SWF 6.
fn event_flags(r: &mut Reader) -> Result<u32> {
    if r.version <= 5 {
        Ok(r.u16()? as u32)
    } else {
        r.u32()
    }
}

/// CLIPACTIONS: reserved u16, AllEventFlags, records, and an end flag of
/// the event-flags width.
fn clip_actions<'a>(r: &mut Reader<'a>) -> Result<Vec<ClipAction<'a>>> {
    r.u16()?;
    event_flags(r)?;
    let mut out = Vec::new();
    loop {
        let events = event_flags(r)?;
        if events == 0 {
            break;
        }
        let size = r.u32()? as usize;
        let key_code = if r.version >= 6 && events & CLIP_EVENT_KEY_PRESS != 0 {
            Some(r.u8()?)
        } else {
            None
        };
        // The key code byte is counted in the record size.
        let len = if key_code.is_some() { size.saturating_sub(1) } else { size };
        let actions = r.bytes(len)?;
        out.push(ClipAction { events, key_code, actions });
    }
    Ok(out)
}

/// RemoveObject (5): character id and depth.
pub(crate) fn remove_object<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let depth = r.u16()?;
    Ok(Tag::RemoveObject { depth, id: Some(id) })
}

/// RemoveObject2 (28): depth only.
pub(crate) fn remove_object_2<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let depth = r.u16()?;
    Ok(Tag::RemoveObject { depth, id: None })
}

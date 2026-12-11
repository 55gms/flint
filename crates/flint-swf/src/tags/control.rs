//! Control, metadata and script-container tags (SWF 19, chapters 3 and 5).
//!
//! Each parser reads one tag body from `r` and leaves anything it does not
//! understand unread, so `parse_tag` can report the leftover bytes.

use crate::error::Result;
use crate::read::{Reader, SwfStr};
use crate::tag::Tag;
use crate::types::{Rect, Rgb};

/// SetBackgroundColor (9).
pub(crate) fn set_background_color<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    Ok(Tag::SetBackgroundColor(Rgb::read(r)?))
}

/// FrameLabel (43). SWF 6 added an optional NamedAnchor byte.
pub(crate) fn frame_label<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let name = r.str()?;
    let anchor = if r.remaining() > 0 { r.u8()? == 1 } else { false };
    Ok(Tag::FrameLabel { name, anchor })
}

/// ScriptLimits (65).
pub(crate) fn script_limits<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let max_recursion = r.u16()?;
    let timeout_secs = r.u16()?;
    Ok(Tag::ScriptLimits { max_recursion, timeout_secs })
}

/// SetTabIndex (66).
pub(crate) fn set_tab_index<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let depth = r.u16()?;
    let index = r.u16()?;
    Ok(Tag::SetTabIndex { depth, index })
}

/// FileAttributes (69): one flag byte, then 24 reserved bits. Some encoders
/// write only the flag byte, so the reserved bytes are skipped as far as they
/// exist.
pub(crate) fn file_attributes<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let flags = r.u8()?;
    r.skip(r.remaining().min(3))?;
    Ok(Tag::FileAttributes {
        use_direct_blit: flags & 0x40 != 0,
        use_gpu: flags & 0x20 != 0,
        has_metadata: flags & 0x10 != 0,
        is_as3: flags & 0x08 != 0,
        use_network: flags & 0x01 != 0,
    })
}

/// `count: u16` then `count` (character id, name) pairs. Used by
/// ExportAssets, ImportAssets and SymbolClass. Never preallocates from the
/// count: every entry costs at least three bytes, so a bad count runs into
/// `Eof` instead of a huge allocation.
fn id_names<'a>(r: &mut Reader<'a>) -> Result<Vec<(u16, SwfStr<'a>)>> {
    let count = r.u16()?;
    let mut out = Vec::new();
    for _ in 0..count {
        let id = r.u16()?;
        let name = r.str()?;
        out.push((id, name));
    }
    Ok(out)
}

/// ExportAssets (56).
pub(crate) fn export_assets<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    Ok(Tag::ExportAssets(id_names(r)?))
}

/// ImportAssets (57) and ImportAssets2 (71). ImportAssets2 has two reserved
/// bytes after the URL.
pub(crate) fn import_assets<'a>(r: &mut Reader<'a>, v2: bool) -> Result<Tag<'a>> {
    let url = r.str()?;
    if v2 {
        r.skip(2)?;
    }
    let assets = id_names(r)?;
    Ok(Tag::ImportAssets { url, assets })
}

/// SymbolClass (76).
pub(crate) fn symbol_class<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    Ok(Tag::SymbolClass(id_names(r)?))
}

/// Metadata (77): one XML string.
pub(crate) fn metadata<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    Ok(Tag::Metadata(r.str()?))
}

/// DefineScalingGrid (78).
pub(crate) fn define_scaling_grid<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let rect = Rect::read(r)?;
    Ok(Tag::DefineScalingGrid { id, rect })
}

/// `count: EncodedU32` then `count` (EncodedU32, string) pairs.
fn u32_names<'a>(r: &mut Reader<'a>) -> Result<Vec<(u32, SwfStr<'a>)>> {
    let count = r.encoded_u32()?;
    let mut out = Vec::new();
    for _ in 0..count {
        let n = r.encoded_u32()?;
        let name = r.str()?;
        out.push((n, name));
    }
    Ok(out)
}

/// DefineSceneAndFrameLabelData (86): scenes as (frame offset, name), then
/// frame labels as (frame number, label).
pub(crate) fn define_scene_and_frame_label_data<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let scenes = u32_names(r)?;
    let labels = u32_names(r)?;
    Ok(Tag::DefineSceneAndFrameLabelData { scenes, labels })
}

/// DefineBinaryData (87): id, four reserved bytes, then the data.
pub(crate) fn define_binary_data<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    r.skip(4)?;
    Ok(Tag::DefineBinaryData { id, data: r.rest() })
}

/// DoInitAction (59).
pub(crate) fn do_init_action<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let sprite_id = r.u16()?;
    Ok(Tag::DoInitAction { sprite_id, actions: r.rest() })
}

/// DoABC (72): the whole body is the ABC file, with no flags or name.
pub(crate) fn do_abc<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    Ok(Tag::DoAbc { lazy: false, name: SwfStr(&[]), data: r.rest() })
}

/// DoABC2 (82): flags (bit 0 = lazy initialize), name, then the ABC file.
pub(crate) fn do_abc2<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let flags = r.u32()?;
    let name = r.str()?;
    Ok(Tag::DoAbc { lazy: flags & 1 != 0, name, data: r.rest() })
}

/// DefineSprite (39): the body after the header is a tag stream for
/// `crate::stream::tag_records`.
pub(crate) fn define_sprite<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let frame_count = r.u16()?;
    Ok(Tag::DefineSprite { id, frame_count, tags: r.rest() })
}

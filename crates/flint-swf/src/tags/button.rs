//! Button tags (SWF 19, chapter 12): DefineButton, DefineButton2,
//! DefineButtonCxform and DefineButtonSound.

use crate::error::Result;
use crate::read::Reader;
use crate::tag::Tag;
use crate::types::{BlendMode, ColorTransform, Filter, Matrix, SoundInfo};

/// DefineButton (7) and DefineButton2 (34).
#[derive(Debug, Clone, PartialEq)]
pub struct Button<'a> {
    pub id: u16,
    /// DefineButton2 only; always false for DefineButton.
    pub track_as_menu: bool,
    pub records: Vec<ButtonRecord>,
    pub actions: Vec<ButtonAction<'a>>,
}

/// One BUTTONRECORD: a character shown in some of the button's states.
#[derive(Debug, Clone, PartialEq)]
pub struct ButtonRecord {
    /// State flags: 0x01 up, 0x02 over, 0x04 down, 0x08 hit test.
    pub states: u8,
    pub id: u16,
    pub depth: u16,
    pub matrix: Matrix,
    /// DefineButton2 only (CXFORMWITHALPHA).
    pub color_transform: Option<ColorTransform>,
    pub filters: Option<Vec<Filter>>,
    pub blend_mode: Option<BlendMode>,
}

pub const BUTTON_STATE_UP: u8 = 0x01;
pub const BUTTON_STATE_OVER: u8 = 0x02;
pub const BUTTON_STATE_DOWN: u8 = 0x04;
pub const BUTTON_STATE_HIT_TEST: u8 = 0x08;

/// One BUTTONCONDACTION.
#[derive(Debug, Clone, PartialEq)]
pub struct ButtonAction<'a> {
    /// The 16 condition bits as a little-endian integer (0x08 is
    /// OverDownToOverUp; the key code is in bits 9 to 15).
    pub conditions: u16,
    /// AVM1 action bytes.
    pub actions: &'a [u8],
}

/// OverDownToOverUp, the condition of a DefineButton's single action block.
pub const BUTTON_COND_OVER_DOWN_TO_OVER_UP: u16 = 0x08;

/// BUTTONRECORDs up to the zero end flag. `v2` adds the colour transform,
/// filters and blend mode.
fn button_records(r: &mut Reader, v2: bool) -> Result<Vec<ButtonRecord>> {
    let mut out = Vec::new();
    loop {
        let flags = r.u8()?;
        if flags == 0 {
            break;
        }
        let id = r.u16()?;
        let depth = r.u16()?;
        let matrix = Matrix::read(r)?;
        let (color_transform, filters, blend_mode) = if v2 {
            let ct = ColorTransform::read(r, true)?;
            let filters = if flags & 0x10 != 0 { Some(Filter::read_list(r)?) } else { None };
            let blend = if flags & 0x20 != 0 {
                Some(BlendMode::from_u8(r.u8()?).unwrap_or_default())
            } else {
                None
            };
            (Some(ct), filters, blend)
        } else {
            (None, None, None)
        };
        out.push(ButtonRecord {
            states: flags & 0x0f,
            id,
            depth,
            matrix,
            color_transform,
            filters,
            blend_mode,
        });
    }
    Ok(out)
}

/// DefineButton (7): records, then one action block (to the end of the tag)
/// that runs on OverDownToOverUp.
pub(crate) fn define_button<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let records = button_records(r, false)?;
    let actions = vec![ButtonAction {
        conditions: BUTTON_COND_OVER_DOWN_TO_OVER_UP,
        actions: r.rest(),
    }];
    Ok(Tag::DefineButton(Button { id, track_as_menu: false, records, actions }))
}

/// DefineButton2 (34): flags, ActionOffset, records, then BUTTONCONDACTIONs
/// if ActionOffset is non-zero. Each has a u16 size (0 on the last one).
pub(crate) fn define_button_2<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let track_as_menu = r.u8()? & 0x01 != 0;
    let action_offset = r.u16()?;
    let records = button_records(r, true)?;
    let mut actions = Vec::new();
    if action_offset != 0 {
        loop {
            let size = r.u16()? as usize;
            let conditions = r.u16()?;
            let bytes = if size == 0 {
                r.rest()
            } else {
                // The size counts its own field and the conditions.
                r.bytes(size.saturating_sub(4))?
            };
            actions.push(ButtonAction { conditions, actions: bytes });
            if size == 0 {
                break;
            }
        }
    }
    Ok(Tag::DefineButton(Button { id, track_as_menu, records, actions }))
}

/// DefineButtonCxform (23): one CXFORM (no alpha) for the whole button.
pub(crate) fn define_button_cxform<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let transform = ColorTransform::read(r, false)?;
    Ok(Tag::DefineButtonCxform { id, transform })
}

/// DefineButtonSound (17): a sound id (0 for none) and SOUNDINFO for each of
/// OverUpToIdle, IdleToOverUp, OverUpToOverDown and OverDownToOverUp.
pub(crate) fn define_button_sound<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let mut sounds: [Option<(u16, SoundInfo)>; 4] = Default::default();
    for slot in sounds.iter_mut() {
        let sound_id = r.u16()?;
        if sound_id != 0 {
            *slot = Some((sound_id, SoundInfo::read(r)?));
        }
    }
    Ok(Tag::DefineButtonSound { id, sounds })
}

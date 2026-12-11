//! Sound and video tags (SWF 19, chapters 14 and 15). Audio and video
//! data stay as slices.

use crate::error::Result;
use crate::read::Reader;
use crate::tag::Tag;
use crate::types::SoundInfo;

/// DefineSound (14). MP3 data keeps its SeekSamples prefix.
pub(crate) fn define_sound<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let b = r.u8()?;
    let sample_count = r.u32()?;
    Ok(Tag::DefineSound {
        id,
        format: b >> 4,
        rate: (b >> 2) & 3,
        is_16bit: b & 0x02 != 0,
        stereo: b & 0x01 != 0,
        sample_count,
        data: r.rest(),
    })
}

/// StartSound (15).
pub(crate) fn start_sound<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    Ok(Tag::StartSound {
        id,
        info: SoundInfo::read(r)?,
    })
}

/// StartSound2 (89).
pub(crate) fn start_sound_2<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let class_name = r.str()?;
    Ok(Tag::StartSound2 {
        class_name,
        info: SoundInfo::read(r)?,
    })
}

/// SoundStreamHead (18, version 1) and SoundStreamHead2 (45, version 2).
/// LatencySeek is read for MP3 when the tag has it (some encoders leave it
/// out).
pub(crate) fn sound_stream_head<'a>(r: &mut Reader<'a>, version: u8) -> Result<Tag<'a>> {
    let p = r.u8()?;
    let s = r.u8()?;
    let samples_per_block = r.u16()?;
    let format = s >> 4;
    let latency_seek = if format == 2 && r.remaining() >= 2 {
        Some(r.i16()?)
    } else {
        None
    };
    Ok(Tag::SoundStreamHead {
        version,
        playback_rate: (p >> 2) & 3,
        playback_16bit: p & 0x02 != 0,
        playback_stereo: p & 0x01 != 0,
        format,
        rate: (s >> 2) & 3,
        is_16bit: s & 0x02 != 0,
        stereo: s & 0x01 != 0,
        samples_per_block,
        latency_seek,
    })
}

/// DefineVideoStream (60).
pub(crate) fn define_video_stream<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    let id = r.u16()?;
    let frames = r.u16()?;
    let width = r.u16()?;
    let height = r.u16()?;
    let b = r.u8()?;
    let codec = r.u8()?;
    Ok(Tag::DefineVideoStream {
        id,
        frames,
        width,
        height,
        deblocking: (b >> 1) & 7,
        smoothing: b & 0x01 != 0,
        codec,
    })
}

/// VideoFrame (61).
pub(crate) fn video_frame<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>> {
    Ok(Tag::VideoFrame {
        stream_id: r.u16()?,
        frame: r.u16()?,
        data: r.rest(),
    })
}

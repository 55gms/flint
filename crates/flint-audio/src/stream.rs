//! Timeline sound streams (SoundStreamHead + one SoundStreamBlock per
//! frame): a timeline's blocks are joined into one sound, and each block's
//! frame remembers where in that sound it starts.

use crate::{Codec, Decodable, Pcm, SoundFormat};

/// A timeline's stream, ready to register.
#[derive(Debug, Clone)]
pub struct Assembled {
    pub sound: Decodable,
    /// (frame, ms into the sound where its block starts), in frame order.
    pub starts: Vec<(u16, f64)>,
    /// Length of the whole sound, ms.
    pub len_ms: f64,
}

impl Assembled {
    /// Where playback for `frame` starts, if that frame has a block.
    pub fn start_of(&self, frame: u16) -> Option<f64> {
        let i = self.starts.binary_search_by_key(&frame, |s| s.0).ok()?;
        Some(self.starts[i].1)
    }
}

/// Joins `blocks` (frame, SoundStreamBlock body) of one stream.
pub fn assemble(format: &SoundFormat, blocks: &[(u16, &[u8])]) -> Assembled {
    let rate = format.rate.max(1) as f64;
    let mut starts = Vec::with_capacity(blocks.len());
    let mut total = 0u64;
    let sound = match format.codec {
        Codec::Mp3 => {
            // Each block: SampleCount (u16), SeekSamples (i16), frames.
            let mut mp3 = Vec::new();
            for (f, b) in blocks {
                starts.push((*f, total as f64 * 1000.0 / rate));
                if b.len() >= 4 {
                    total += u16::from_le_bytes([b[0], b[1]]) as u64;
                    mp3.extend_from_slice(&b[4..]);
                }
            }
            Decodable::Mp3(mp3)
        }
        Codec::Speex | Codec::Unknown => {
            for (f, _) in blocks {
                starts.push((*f, 0.0));
            }
            Decodable::Silent
        }
        _ => {
            // Every block decodes on its own (ADPCM blocks carry their own
            // headers).
            let mut pcm = Pcm { rate: format.rate, channels: if format.stereo { 2 } else { 1 }, samples: Vec::new() };
            for (f, b) in blocks {
                let r = pcm.rate.max(1) as f64;
                starts.push((*f, total as f64 * 1000.0 / r));
                if let Some(p) = crate::decode::decode(format, b) {
                    pcm.rate = p.rate;
                    pcm.channels = p.channels;
                    total += p.frames() as u64;
                    pcm.samples.extend_from_slice(&p.samples);
                }
            }
            if pcm.samples.is_empty() { Decodable::Silent } else { Decodable::Pcm(pcm) }
        }
    };
    let rate = match &sound {
        Decodable::Pcm(p) => p.rate.max(1) as f64,
        _ => rate,
    };
    Assembled { sound, starts, len_ms: total as f64 * 1000.0 / rate }
}

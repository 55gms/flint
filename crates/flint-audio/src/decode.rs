//! SWF sound codecs decoded in Rust: uncompressed PCM, ADPCM and
//! Nellymoser. MP3 is left to the page (`decodeAudioData`).

use crate::{Codec, Pcm, SoundFormat};

/// Codecs decoded directly in Rust (matches the arms of `decode`).
pub const DECODED_CODECS: &[Codec] = &[
    Codec::PcmNative,
    Codec::PcmLe,
    Codec::Adpcm,
    Codec::Nellymoser,
    Codec::Nellymoser8k,
    Codec::Nellymoser16k,
];

/// Decodes one complete PCM, ADPCM or Nellymoser buffer. `None` for MP3
/// and the codecs Flint cannot play (Speex).
pub fn decode(format: &SoundFormat, data: &[u8]) -> Option<Pcm> {
    let channels = if format.stereo { 2 } else { 1 };
    let samples = match format.codec {
        Codec::PcmNative | Codec::PcmLe => pcm(data, format.is_16bit),
        Codec::Adpcm => adpcm(data, channels),
        Codec::Nellymoser => return Some(Pcm { rate: format.rate, channels: 1, samples: crate::nellymoser::decode(data) }),
        Codec::Nellymoser8k => return Some(Pcm { rate: 8000, channels: 1, samples: crate::nellymoser::decode(data) }),
        Codec::Nellymoser16k => return Some(Pcm { rate: 16000, channels: 1, samples: crate::nellymoser::decode(data) }),
        Codec::Mp3 | Codec::Speex | Codec::Unknown => return None,
    };
    Some(Pcm { rate: format.rate, channels, samples })
}

/// 8-bit unsigned or 16-bit little-endian signed samples, interleaved.
fn pcm(data: &[u8], is_16bit: bool) -> Vec<f32> {
    if is_16bit {
        data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
    } else {
        data.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect()
    }
}

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];

const INDEX_2: [i32; 2] = [-1, 2];
const INDEX_3: [i32; 4] = [-1, -1, 2, 4];
const INDEX_4: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
const INDEX_5: [i32; 16] = [-1, -1, -1, -1, -1, -1, -1, -1, 1, 2, 4, 6, 8, 10, 13, 16];

/// Most-significant-bit-first reader.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn left(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.pos)
    }

    fn read(&mut self, n: u32) -> Option<u32> {
        if self.left() < n as usize {
            return None;
        }
        let mut v = 0u32;
        for _ in 0..n {
            let byte = self.data[self.pos / 8];
            let bit = (byte >> (7 - self.pos % 8)) & 1;
            v = (v << 1) | bit as u32;
            self.pos += 1;
        }
        Some(v)
    }
}

/// SWF ADPCM: a 2-bit code size, then packets of 4096 samples per channel,
/// each opening with a 16-bit sample and a 6-bit step index per channel.
fn adpcm(data: &[u8], channels: u8) -> Vec<f32> {
    let ch = channels as usize;
    let mut r = Bits { data, pos: 0 };
    let Some(size) = r.read(2) else {
        return Vec::new();
    };
    let bits = size + 2;
    let table: &[i32] = match bits {
        2 => &INDEX_2,
        3 => &INDEX_3,
        4 => &INDEX_4,
        _ => &INDEX_5,
    };
    let sign = 1u32 << (bits - 1);
    let mut out = Vec::new();
    let mut sample = [0i32; 2];
    let mut index = [0i32; 2];
    'packets: loop {
        for c in 0..ch {
            let (Some(s), Some(i)) = (r.read(16), r.read(6)) else {
                break 'packets;
            };
            sample[c] = s as u16 as i16 as i32;
            index[c] = i as i32;
            out.push(sample[c] as f32 / 32768.0);
        }
        for _ in 1..4096 {
            for c in 0..ch {
                let Some(code) = r.read(bits) else {
                    break 'packets;
                };
                let mut step = STEPS[index[c] as usize];
                let mut delta = step >> (bits - 1);
                let mut mask = sign >> 1;
                while mask != 0 {
                    if code & mask != 0 {
                        delta += step;
                    }
                    step >>= 1;
                    mask >>= 1;
                }
                if code & sign != 0 {
                    sample[c] -= delta;
                } else {
                    sample[c] += delta;
                }
                sample[c] = sample[c].clamp(-32768, 32767);
                index[c] = (index[c] + table[(code & (sign - 1)) as usize]).clamp(0, 88);
                out.push(sample[c] as f32 / 32768.0);
            }
        }
    }
    // A packet cut short in the middle of a sample frame.
    out.truncate(out.len() / ch * ch);
    out
}

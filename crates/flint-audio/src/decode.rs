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
        data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 * (1.0 / 32768.0)).collect()
    } else {
        data.iter().map(|&b| (b as f32 - 128.0) * (1.0 / 128.0)).collect()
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

/// Most-significant-bit-first buffered reader.
struct Bits<'a> {
    data: &'a [u8],
    idx: usize,
    buf: u64,
    avail: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits { data, idx: 0, buf: 0, avail: 0 }
    }

    #[inline(always)]
    fn refill(&mut self) {
        while self.avail <= 56 && self.idx < self.data.len() {
            self.buf = (self.buf << 8) | self.data[self.idx] as u64;
            self.idx += 1;
            self.avail += 8;
        }
    }

    #[inline(always)]
    fn read(&mut self, n: u32) -> Option<u32> {
        if self.avail < n {
            self.refill();
            if self.avail < n {
                return None;
            }
        }
        self.avail -= n;
        Some(((self.buf >> self.avail) & ((1u64 << n) - 1)) as u32)
    }
}

fn adpcm_loop<const BITS: u32, const CH: usize>(mut r: Bits<'_>, table: &[i32]) -> Vec<f32> {
    const INV: f32 = 1.0 / 32768.0;
    let sign = 1u32 << (BITS - 1);
    let mag_mask = sign - 1;
    let est = (r.data.len().saturating_mul(8) / BITS as usize).min(16_000_000);
    let mut out = Vec::with_capacity(est);
    let mut sample = [0i32; CH];
    let mut index = [0i32; CH];
    'packets: loop {
        for c in 0..CH {
            let (Some(s), Some(i)) = (r.read(16), r.read(6)) else {
                break 'packets;
            };
            sample[c] = s as u16 as i16 as i32;
            index[c] = (i as i32).min(88);
            out.push(sample[c] as f32 * INV);
        }
        for _ in 1..4096 {
            for c in 0..CH {
                let Some(code) = r.read(BITS) else {
                    break 'packets;
                };
                let step = STEPS[index[c] as usize];
                let mut delta = step >> (BITS - 1);
                if BITS >= 2 && (code & (sign >> 1)) != 0 {
                    delta += step;
                }
                if BITS >= 3 && (code & (sign >> 2)) != 0 {
                    delta += step >> 1;
                }
                if BITS >= 4 && (code & (sign >> 3)) != 0 {
                    delta += step >> 2;
                }
                if BITS >= 5 && (code & (sign >> 4)) != 0 {
                    delta += step >> 3;
                }
                if code & sign != 0 {
                    sample[c] -= delta;
                } else {
                    sample[c] += delta;
                }
                sample[c] = sample[c].clamp(-32768, 32767);
                index[c] = (index[c] + table[(code & mag_mask) as usize]).clamp(0, 88);
                out.push(sample[c] as f32 * INV);
            }
        }
    }
    // A packet cut short in the middle of a sample frame.
    out.truncate(out.len() / CH * CH);
    out
}

/// SWF ADPCM: a 2-bit code size, then packets of 4096 samples per channel,
/// each opening with a 16-bit sample and a 6-bit step index per channel.
fn adpcm(data: &[u8], channels: u8) -> Vec<f32> {
    let mut r = Bits::new(data);
    let Some(size) = r.read(2) else {
        return Vec::new();
    };
    let bits = size + 2;
    match (bits, channels) {
        (2, 1) => adpcm_loop::<2, 1>(r, &INDEX_2),
        (3, 1) => adpcm_loop::<3, 1>(r, &INDEX_3),
        (4, 1) => adpcm_loop::<4, 1>(r, &INDEX_4),
        (_, 1) => adpcm_loop::<5, 1>(r, &INDEX_5),
        (2, _) => adpcm_loop::<2, 2>(r, &INDEX_2),
        (3, _) => adpcm_loop::<3, 2>(r, &INDEX_3),
        (4, _) => adpcm_loop::<4, 2>(r, &INDEX_4),
        (_, _) => adpcm_loop::<5, 2>(r, &INDEX_5),
    }
}

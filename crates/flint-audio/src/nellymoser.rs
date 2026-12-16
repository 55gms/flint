//! Nellymoser Asao decoding (SWF sound format 4, 5 and 6).
//!
//! Adapted from nellymoser-rs (https://github.com/ruffle-rs/nellymoser,
//! commit d933486), under the MIT License:
//!
//! Copyright (c) 2021 relrelb
//! Copyright (c) 2007 a840bda5870ba11f19698ff6eb9581dfb0f95fa5,
//!                    539459aeb7d425140b62a3ec7dbf6dc8e408a306, and
//!                    520e17cd55896441042b14df2566a6eb610ed444
//! Copyright (c) 2007 Loic Minier <lool at dooz.org>
//!                    Benjamin Larsson
//!
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit
//! persons to whom the Software is furnished to do so, subject to the
//! following conditions: The above copyright notice and this permission
//! notice shall be included in all copies or substantial portions of the
//! Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND.
//!
//! Changes for Flint: a small bit reader replaces bitstream-io and an IMDCT
//! through a DCT-IV and a 64-point FFT replaces rustdct; whole buffers are
//! decoded at once.

use std::sync::OnceLock;

use crate::nelly_tables::*;

const BLOCK_LEN: usize = 64;
const HEADER_BITS: u32 = 116;
const DETAIL_BITS: i32 = 198;
const BUF_LEN: usize = 128;
const FILL_LEN: usize = 124;
const BIT_CAP: i32 = 6;
const BASE_OFF: i32 = 4228;
const BASE_SHIFT: i32 = 19;
const SAMPLES: usize = BUF_LEN * 2;

/// Least-significant-bit-first reader over one block.
struct Bits<'a> {
    data: &'a [u8],
    pos: u32,
}

impl Bits<'_> {
    /// `n` (at most 25) bits; past the end reads zeros.
    fn read(&mut self, n: u32) -> u32 {
        let at = (self.pos / 8) as usize;
        let mut w = [0u8; 4];
        for (i, b) in w.iter_mut().enumerate() {
            *b = self.data.get(at + i).copied().unwrap_or(0);
        }
        let v = (u32::from_le_bytes(w) >> (self.pos % 8)) & ((1u32 << n) - 1);
        self.pos += n;
        v
    }
}

/// The IMDCT's precomputed factors: the sine window (with the decoder's
/// 1/8 scale), the DCT-IV's pre- and post-twiddles and the FFT's.
struct Imdct {
    window: [f32; SAMPLES],
    pre: [(f32, f32); BUF_LEN / 2],
    post: [(f32, f32); BUF_LEN / 2],
    fft: [(f32, f32); BUF_LEN / 4],
}

fn imdct() -> &'static Imdct {
    static T: OnceLock<Imdct> = OnceLock::new();
    T.get_or_init(|| {
        use std::f64::consts::PI;
        let n = BUF_LEN as f64;
        let mut t = Imdct { window: [0.0; SAMPLES], pre: [(0.0, 0.0); BUF_LEN / 2], post: [(0.0, 0.0); BUF_LEN / 2], fft: [(0.0, 0.0); BUF_LEN / 4] };
        for (i, w) in t.window.iter_mut().enumerate() {
            *w = (((i as f64 + 0.5) / 128.0 * PI / 2.0).sin() / 8.0) as f32;
        }
        for k in 0..BUF_LEN / 2 {
            let a = -PI * (4.0 * k as f64 + 1.0) / (4.0 * n);
            t.pre[k] = (a.cos() as f32, a.sin() as f32);
            let b = -PI * k as f64 / n;
            t.post[k] = (b.cos() as f32, b.sin() as f32);
        }
        for (k, f) in t.fft.iter_mut().enumerate() {
            let a = -2.0 * PI * k as f64 / (n / 2.0);
            *f = (a.cos() as f32, a.sin() as f32);
        }
        t
    })
}

/// In-place radix-2 FFT of `BUF_LEN / 2` points.
fn fft(re: &mut [f32; BUF_LEN / 2], im: &mut [f32; BUF_LEN / 2], tw: &[(f32, f32); BUF_LEN / 4]) {
    const N: usize = BUF_LEN / 2;
    let bits = N.trailing_zeros();
    for i in 0..N {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= N {
        let step = N / len;
        for start in (0..N).step_by(len) {
            for k in 0..len / 2 {
                let (c, s) = tw[k * step];
                let (a, b) = (start + k, start + k + len / 2);
                let (xr, xi) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - xr;
                im[b] = im[a] - xi;
                re[a] += xr;
                im[a] += xi;
            }
        }
        len *= 2;
    }
}

/// DCT-IV of `BUF_LEN` coefficients, through a half-length complex FFT:
/// u[m] = Σ x[k] cos(π/N (m + 1/2)(k + 1/2)).
fn dct4(x: &[f32; BUF_LEN], t: &Imdct) -> [f32; BUF_LEN] {
    const H: usize = BUF_LEN / 2;
    let (mut re, mut im) = ([0f32; H], [0f32; H]);
    for k in 0..H {
        let (a, b) = (x[2 * k], x[BUF_LEN - 1 - 2 * k]);
        let (c, s) = t.pre[k];
        re[k] = a * c - b * s;
        im[k] = a * s + b * c;
    }
    fft(&mut re, &mut im, &t.fft);
    let mut u = [0f32; BUF_LEN];
    for k in 0..H {
        let (c, s) = t.post[k];
        let (yr, yi) = (re[k] * c - im[k] * s, re[k] * s + im[k] * c);
        u[2 * k] = yr;
        u[BUF_LEN - 1 - 2 * k] = -yi;
    }
    u
}

/// Decodes whole 64-byte blocks (256 mono samples each) to samples in
/// [-1, 1].
pub fn decode(data: &[u8]) -> Vec<f32> {
    let mut state = [0f32; BUF_LEN];
    let mut out = Vec::with_capacity(data.len() / BLOCK_LEN * SAMPLES);
    for block in data.chunks_exact(BLOCK_LEN) {
        let s = decode_block(block, &mut state);
        out.extend(s.iter().map(|v| (v / 32768.0).clamp(-1.0, 1.0)));
    }
    out
}

fn decode_block(block: &[u8], state: &mut [f32; BUF_LEN]) -> [f32; SAMPLES] {
    let mut buf = [0f32; BUF_LEN];
    let mut pows = [0f32; BUF_LEN];
    {
        let mut r = Bits { data: block, pos: 0 };
        let mut val = NELLY_INIT_TABLE[r.read(6) as usize] as f32;
        let mut ptr = 0;
        for (i, x) in NELLY_BAND_SIZES_TABLE.iter().enumerate() {
            if i > 0 {
                val += NELLY_DELTA_TABLE[r.read(5) as usize] as f32;
            }
            let pval = (val / 2048.0).exp2();
            for _ in 0..*x {
                buf[ptr] = val;
                pows[ptr] = pval;
                ptr += 1;
            }
        }
    }

    let bits = {
        let mut max = buf.iter().fold(0, |a, &b| a.max(b as i32));
        let mut shift = headroom(&mut max) - 16;

        let mut sbuf = [0i16; BUF_LEN];
        for i in 0..FILL_LEN {
            sbuf[i] = signed_shift(buf[i] as i32, shift) as i16;
            sbuf[i] = ((3 * sbuf[i] as i32) >> 2) as i16;
        }

        let mut sum: i32 = sbuf.iter().map(|&s| s as i32).sum();

        shift += 11;
        let shift_saved = shift;
        sum -= DETAIL_BITS << shift;
        shift += headroom(&mut sum);
        let mut small_off = (BASE_OFF * (sum >> 16)) >> 15;
        shift = shift_saved - (BASE_SHIFT + shift - 31);

        small_off = signed_shift(small_off, shift);

        let mut bitsum = sum_bits(&sbuf, shift_saved, small_off as i16);
        if bitsum != DETAIL_BITS {
            let mut off = bitsum - DETAIL_BITS;
            shift = 0;
            while off.abs() <= 16383 {
                off *= 2;
                shift += 1;
            }

            off = (off * BASE_OFF) >> 15;
            shift = shift_saved - (BASE_SHIFT + shift - 15);

            off = signed_shift(off, shift);

            let mut last_off = small_off;
            let mut last_bitsum = bitsum;
            let mut last_j = 0;
            for j in 1..20 {
                last_off = small_off;
                small_off += off;
                last_bitsum = bitsum;
                last_j = j;

                bitsum = sum_bits(&sbuf, shift_saved, small_off as i16);

                if (bitsum - DETAIL_BITS) * (last_bitsum - DETAIL_BITS) <= 0 {
                    break;
                }
            }

            let mut big_off;
            let mut big_bitsum;
            let mut small_bitsum;
            if bitsum > DETAIL_BITS {
                big_off = small_off;
                small_off = last_off;
                big_bitsum = bitsum;
                small_bitsum = last_bitsum;
            } else {
                big_off = last_off;
                big_bitsum = last_bitsum;
                small_bitsum = bitsum;
            }

            while bitsum != DETAIL_BITS && last_j <= 19 {
                off = (big_off + small_off) >> 1;
                bitsum = sum_bits(&sbuf, shift_saved, off as i16);
                if bitsum > DETAIL_BITS {
                    big_off = off;
                    big_bitsum = bitsum;
                } else {
                    small_off = off;
                    small_bitsum = bitsum;
                }
                last_j += 1;
            }

            if (big_bitsum - DETAIL_BITS).abs() >= (small_bitsum - DETAIL_BITS).abs() {
                bitsum = small_bitsum;
            } else {
                small_off = big_off;
                bitsum = big_bitsum;
            }
        }

        let mut bits = [0i32; BUF_LEN];
        for i in 0..FILL_LEN {
            let mut tmp = sbuf[i] as i32 - small_off;
            tmp = ((tmp >> (shift_saved - 1)) + 1) >> 1;
            bits[i] = tmp.clamp(0, BIT_CAP);
        }

        if bitsum > DETAIL_BITS {
            let mut i = 0;
            let mut tmp = 0;
            while tmp < DETAIL_BITS && i < FILL_LEN {
                tmp += bits[i];
                i += 1;
            }
            bits[i - 1] -= tmp - DETAIL_BITS;
            while i < FILL_LEN {
                bits[i] = 0;
                i += 1;
            }
        }

        bits
    };

    let t = imdct();
    let mut samples = [0f32; SAMPLES];
    for half in 0..2 {
        let mut r = Bits { data: block, pos: HEADER_BITS + half as u32 * DETAIL_BITS as u32 };
        let mut input = [0f32; BUF_LEN];
        for j in 0..BUF_LEN {
            let q = if j >= FILL_LEN {
                0.0
            } else if bits[j] <= 0 {
                std::f32::consts::FRAC_1_SQRT_2
            } else {
                let v = r.read(bits[j] as u32);
                NELLY_DEQUANTIZATION_TABLE[((1u32 << bits[j]) - 1 + v) as usize] as f32
            };
            input[j] = q * pows[j];
        }
        // The IMDCT's 2N outputs are the DCT-IV's N, shifted by N/2 and
        // mirrored: y[n] = U(n + N/2), U(m) = u[m], -u[2N-1-m], -u[m-2N].
        let u = dct4(&input, t);
        let out = &mut samples[half * BUF_LEN..(half + 1) * BUF_LEN];
        out.copy_from_slice(state);
        for n in 0..SAMPLES {
            let m = n + BUF_LEN / 2;
            let v = if m < BUF_LEN {
                u[m]
            } else if m < 2 * BUF_LEN {
                -u[2 * BUF_LEN - 1 - m]
            } else {
                -u[m - 2 * BUF_LEN]
            } * t.window[n];
            // Overlap-add: the first half gets the previous block's tail.
            if n < BUF_LEN {
                out[n] += v;
            } else {
                state[n - BUF_LEN] = v;
            }
        }
    }
    samples
}

#[inline]
fn signed_shift(i: i32, shift: i32) -> i32 {
    if shift > 0 { i << shift } else { i >> -shift }
}

fn sum_bits(buf: &[i16; BUF_LEN], shift: i32, off: i16) -> i32 {
    buf[0..FILL_LEN].iter().fold(0i32, |ret, &i| {
        let b = i as i32 - off as i32;
        let b = ((b >> (shift - 1)) + 1) >> 1;
        ret + b.clamp(0, BIT_CAP)
    })
}

fn headroom(la: &mut i32) -> i32 {
    if *la == 0 {
        return 31;
    }
    let l = la.unsigned_abs().leading_zeros() as i32 - 1;
    *la = la.wrapping_mul(1 << l);
    l
}

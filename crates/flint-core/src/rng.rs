//! Bench-mode random numbers: the generator, seeding and range sampling of
//! the Ruffle build the bench compares with (rand 0.8 `SmallRng` on wasm32),
//! so a movie that asks for the same numbers in the same order gets the
//! same ones in both players.

/// xoshiro128++ (Blackman and Vigna, public domain).
#[derive(Debug, Clone)]
pub struct BenchRng {
    s: [u32; 4],
}

impl BenchRng {
    /// The state comes from four PCG32 outputs.
    pub fn new(mut seed: u64) -> BenchRng {
        let mut s = [0u32; 4];
        for w in s.iter_mut() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(11634580027462260723);
            let x = (((seed >> 18) ^ seed) >> 27) as u32;
            *w = x.rotate_right((seed >> 59) as u32);
        }
        BenchRng { s }
    }

    fn next_u32(&mut self) -> u32 {
        let s = &mut self.s;
        let out = s[0].wrapping_add(s[3]).rotate_left(7).wrapping_add(s[0]);
        let t = s[1] << 9;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(11);
        out
    }

    /// In [0, 1), from 52 random bits.
    pub fn next_f64(&mut self) -> f64 {
        let lo = self.next_u32() as u64;
        let hi = self.next_u32() as u64;
        f64::from_bits((((hi << 32) | lo) >> 12) | 0x3ff0_0000_0000_0000) - 1.0
    }

    /// In 0..max (0 when max is not positive), without modulo bias.
    pub fn below(&mut self, max: i32) -> i32 {
        if max <= 0 {
            return 0;
        }
        let range = max as u32;
        let zone = (range << range.leading_zeros()).wrapping_sub(1);
        loop {
            let m = self.next_u32() as u64 * range as u64;
            if m as u32 <= zone {
                return (m >> 32) as i32;
            }
        }
    }
}

//! The buffer behind a ByteArray, and the compression formats it speaks.

use std::io::{Read, Write};

#[derive(Debug, Clone)]
pub struct ByteArray {
    pub data: Vec<u8>,
    pub pos: usize,
    pub little: bool,
    /// 0 or 3.
    pub encoding: u8,
}

impl Default for ByteArray {
    fn default() -> Self {
        ByteArray { data: Vec::new(), pos: 0, little: false, encoding: 3 }
    }
}

/// Refuses to unpack more than this.
const MAX_OUT: u64 = 512 << 20;

impl ByteArray {
    pub fn read(&mut self, n: usize) -> Option<&[u8]> {
        let e = self.pos.checked_add(n)?;
        let r = self.data.get(self.pos..e)?;
        self.pos = e;
        Some(r)
    }

    /// N bytes as a big-endian array, whatever the order in the data.
    pub fn read_be<const N: usize>(&mut self) -> Option<[u8; N]> {
        let little = self.little;
        let mut a: [u8; N] = self.read(N)?.try_into().ok()?;
        if little {
            a.reverse();
        }
        Some(a)
    }

    pub fn write(&mut self, b: &[u8]) {
        let e = self.pos + b.len();
        if self.data.len() < e {
            self.data.resize(e, 0);
        }
        self.data[self.pos..e].copy_from_slice(b);
        self.pos = e;
    }

    pub fn write_be<const N: usize>(&mut self, mut b: [u8; N]) {
        if self.little {
            b.reverse();
        }
        self.write(&b);
    }
}

pub fn inflate(b: &[u8], zlib: bool) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let r = if zlib {
        flate2::read::ZlibDecoder::new(b).take(MAX_OUT).read_to_end(&mut out)
    } else {
        flate2::read::DeflateDecoder::new(b).take(MAX_OUT).read_to_end(&mut out)
    };
    // A truncated stream still gives what it had, as Flash's does.
    (r.is_ok() || !out.is_empty()).then_some(out)
}

pub fn deflate(b: &[u8], zlib: bool) -> Vec<u8> {
    let l = flate2::Compression::best();
    if zlib {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), l);
        let _ = e.write_all(b);
        e.finish().unwrap_or_default()
    } else {
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), l);
        let _ = e.write_all(b);
        e.finish().unwrap_or_default()
    }
}

pub fn unlzma(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    lzma_rs::lzma_decompress(&mut std::io::BufReader::new(b), &mut out).ok()?;
    Some(out)
}

pub fn lzma(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = lzma_rs::lzma_compress(&mut std::io::BufReader::new(b), &mut out);
    out
}

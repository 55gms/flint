//! Byte and bit readers over a borrowed slice. Every out-of-range read is
//! `Err(SwfError::Eof)`.

use crate::error::{Result, SwfError};
use std::borrow::Cow;

/// A NUL-terminated SWF string, kept as raw bytes until the SWF version is
/// known to pick the encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwfStr<'a>(pub &'a [u8]);

impl<'a> SwfStr<'a> {
    /// SWF 6 and later are UTF-8 (lossy); earlier versions are Windows-1252.
    pub fn decode(&self, version: u8) -> Cow<'a, str> {
        if version >= 6 {
            String::from_utf8_lossy(self.0)
        } else {
            encoding_rs::WINDOWS_1252
                .decode_without_bom_handling(self.0)
                .0
        }
    }
}

#[derive(Debug, Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    pub version: u8,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], version: u8) -> Self {
        Reader {
            data,
            pos: 0,
            version,
        }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Reads `n` bytes.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or(SwfError::Eof)?;
        let s = self.data.get(self.pos..end).ok_or(SwfError::Eof)?;
        self.pos = end;
        Ok(s)
    }

    /// Skips `n` bytes.
    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.bytes(n).map(|_| ())
    }

    /// Everything not yet read; the reader is left at the end.
    pub fn rest(&mut self) -> &'a [u8] {
        let s = self.data.get(self.pos..).unwrap_or(&[]);
        self.pos = self.data.len().max(self.pos);
        s
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let s = self.bytes(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(s);
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    pub fn i8(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }
    pub fn i16(&mut self) -> Result<i16> {
        Ok(i16::from_le_bytes(self.array()?))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.array()?))
    }
    pub fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.array()?))
    }

    /// 8.8 fixed point.
    pub fn fixed8(&mut self) -> Result<f32> {
        Ok(self.i16()? as f32 / 256.0)
    }

    /// 16.16 fixed point.
    pub fn fixed16(&mut self) -> Result<f32> {
        Ok(self.i32()? as f32 / 65536.0)
    }

    /// ABC-style variable-length u32 (7 bits per byte, at most 5 bytes).
    pub fn encoded_u32(&mut self) -> Result<u32> {
        let mut out: u32 = 0;
        for i in 0..5 {
            let b = self.u8()?;
            out |= ((b & 0x7f) as u32).checked_shl(i * 7).unwrap_or(0);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Ok(out)
    }

    /// A NUL-terminated string. A missing terminator is `Eof`.
    pub fn str(&mut self) -> Result<SwfStr<'a>> {
        let tail = self.data.get(self.pos..).unwrap_or(&[]);
        let n = tail.iter().position(|&b| b == 0).ok_or(SwfError::Eof)?;
        let s = &tail[..n];
        self.pos += n + 1;
        Ok(SwfStr(s))
    }

    /// Starts reading bit fields. Dropping the returned reader leaves this
    /// reader at the next byte boundary.
    pub fn bits(&mut self) -> BitReader<'_, 'a> {
        BitReader {
            r: self,
            cur: 0,
            left: 0,
        }
    }
}

/// Reads bit fields, most significant bit first. It takes whole bytes from
/// the parent as it needs them, so when it is dropped the parent is already
/// byte-aligned.
pub struct BitReader<'r, 'a> {
    r: &'r mut Reader<'a>,
    cur: u8,
    left: u32,
}

impl BitReader<'_, '_> {
    /// `n` bits (0 to 32) as an unsigned number.
    pub fn ubits(&mut self, mut n: u32) -> Result<u32> {
        if n > 32 {
            return Err(SwfError::Invalid("bit count over 32"));
        }
        let mut out: u64 = 0;
        while n > 0 {
            if self.left == 0 {
                self.cur = self.r.u8()?;
                self.left = 8;
            }
            let take = self.left.min(n);
            let mask = ((1u16 << take) - 1) as u8;
            let v = (self.cur >> (self.left - take)) & mask;
            out = (out << take) | v as u64;
            self.left -= take;
            n -= take;
        }
        Ok(out as u32)
    }

    /// `n` bits as a sign-extended number; 0 bits is 0.
    pub fn sbits(&mut self, n: u32) -> Result<i32> {
        if n == 0 {
            return Ok(0);
        }
        let v = self.ubits(n)?;
        let shift = 32 - n;
        Ok(((v << shift) as i32) >> shift)
    }

    /// `n` bits as 16.16 fixed point.
    pub fn fbits(&mut self, n: u32) -> Result<f32> {
        Ok(self.sbits(n)? as f32 / 65536.0)
    }

    pub fn flag(&mut self) -> Result<bool> {
        Ok(self.ubits(1)? != 0)
    }
}

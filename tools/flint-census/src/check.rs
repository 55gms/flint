//! `flint-census check`: chunk equality, truncation and byte-flip passes
//! over one SWF. Each pass returns `Err(reason)` on failure.

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use flint_swf::{Header, StreamDecoder, tag_name};

use crate::collect::collect;

type Sig = (Option<Header>, Vec<(u16, usize, usize, bool)>);

/// Pushes `bytes` in the given chunk sizes, draining tags after each push.
fn decode(bytes: &[u8], chunk: impl Fn(usize) -> usize) -> Sig {
    let mut d = StreamDecoder::new();
    let mut tags = Vec::new();
    let mut pos = 0;
    let mut failed = false;
    while pos < bytes.len() {
        let n = chunk(pos).max(1).min(bytes.len() - pos);
        if d.push(&bytes[pos..pos + n]).is_err() {
            failed = true;
            break;
        }
        pos += n;
        while let Some(t) = d.next_tag() {
            tags.push((t.code, t.offset, t.data.len(), t.truncated));
        }
    }
    if !failed {
        let _ = d.finish();
        while let Some(t) = d.next_tag() {
            tags.push((t.code, t.offset, t.data.len(), t.truncated));
        }
    }
    (d.header().cloned(), tags)
}

fn same(a: &Sig, b: &Sig) -> Result<(), String> {
    if a.0 != b.0 {
        return Err(format!("header differs: {:?} vs {:?}", a.0, b.0));
    }
    if a.1.len() != b.1.len() {
        return Err(format!("{} tags vs {}", a.1.len(), b.1.len()));
    }
    for (x, y) in a.1.iter().zip(&b.1) {
        if x != y {
            return Err(format!(
                "tag differs: {} at {} vs {} at {}",
                tag_name(x.0),
                x.1,
                tag_name(y.0),
                y.1
            ));
        }
    }
    Ok(())
}

pub fn chunk_equality(bytes: &[u8]) -> Result<(), String> {
    let whole = decode(bytes, |_| usize::MAX);
    if whole.0.is_none() {
        return Err("no header".into());
    }
    let small = decode(bytes, |pos| if pos < 256 * 1024 { 1 } else { 4096 });
    same(&whole, &small).map_err(|e| format!("1-byte chunks: {e}"))?;
    same(&whole, &decode(bytes, |_| 13)).map_err(|e| format!("13-byte chunks: {e}"))?;
    same(&whole, &decode(bytes, |_| 4096)).map_err(|e| format!("4096-byte chunks: {e}"))?;
    Ok(())
}

/// Runs the whole census walk on `bytes`, catching panics.
fn census_no_panic(bytes: &[u8], what: &str) -> Result<(), String> {
    let start = Instant::now();
    let r = catch_unwind(AssertUnwindSafe(|| {
        collect("check", "check", bytes);
    }));
    if r.is_err() {
        return Err(format!("{what}: panic"));
    }
    let t = start.elapsed();
    if t > Duration::from_secs(10) {
        return Err(format!("{what}: took {:.1}s", t.as_secs_f32()));
    }
    Ok(())
}

pub fn truncation(bytes: &[u8]) -> Result<(), String> {
    for i in 1..=16 {
        let len = bytes.len() * i / 17;
        census_no_panic(&bytes[..len], &format!("cut at {len}"))?;
    }
    Ok(())
}

/// The file with its body decompressed and the signature set to `FWS`.
fn uncompressed(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() < 8 {
        return Err("file under 8 bytes".into());
    }
    let mut out = b"FWS".to_vec();
    out.extend_from_slice(&bytes[3..8]);
    match &bytes[..3] {
        b"FWS" => out.extend_from_slice(&bytes[8..]),
        b"CWS" => {
            // A file cut short still gives what it has.
            let mut z = flate2::read::ZlibDecoder::new(&bytes[8..]);
            let mut buf = Vec::new();
            let _ = z.read_to_end(&mut buf);
            out.extend_from_slice(&buf);
        }
        b"ZWS" => {
            // ZWS: u32 compressed length, then LZMA properties and data
            // without the 8-byte size of a .lzma header.
            if bytes.len() < 17 {
                return Err("ZWS file too short".into());
            }
            let mut lz = bytes[12..17].to_vec();
            lz.extend_from_slice(&u64::MAX.to_le_bytes());
            lz.extend_from_slice(&bytes[17..]);
            let mut buf = Vec::new();
            let _ = lzma_rs::lzma_decompress(&mut &lz[..], &mut buf);
            out.extend_from_slice(&buf);
        }
        _ => return Err("not a SWF".into()),
    }
    Ok(out)
}

pub fn byte_flips(bytes: &[u8], seed: [u8; 32]) -> Result<(), String> {
    let mut data = uncompressed(bytes)?;
    if data.len() <= 8 {
        return Err("empty body".into());
    }
    let mut x = u64::from_le_bytes(seed[..8].try_into().unwrap_or([1; 8])) | 1;
    let body = data.len() - 8;
    for _ in 0..64 {
        // xorshift64
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let i = 8 + (x % body as u64) as usize;
        let bit = 1u8 << ((x >> 32) % 8);
        data[i] ^= bit;
    }
    census_no_panic(&data, "byte flips")
}

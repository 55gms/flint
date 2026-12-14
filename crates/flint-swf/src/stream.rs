//! Streaming SWF decoder: signature, header and raw tag records, fed chunk
//! by chunk as bytes arrive. A chunk may end anywhere.

use std::io::Write;

use flate2::{Decompress, FlushDecompress, Status};
use lzma_rs::decompress::{Options, Stream, UnpackedSize};

use crate::error::{Result, SwfError};
use crate::read::Reader;
use crate::types::Rect;

/// Body bytes are drained from the front of the buffer once the read cursor
/// passes this many bytes.
const DRAIN_AT: usize = 64 * 1024;
/// Cap on the LZMA dictionary a stream may ask us to allocate.
const LZMA_MEM_LIMIT: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    None,
    Zlib,
    Lzma,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub compression: Compression,
    pub version: u8,
    /// The length the file declares for itself (header included).
    pub uncompressed_len: u32,
    pub stage: Rect,
    pub frame_rate: f32,
    pub frame_count: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRecord {
    pub code: u16,
    /// Where the tag header starts in the uncompressed stream, counted from
    /// the start of the file.
    pub offset: usize,
    /// The header has a 4-byte length (6 bytes in all, else 2).
    pub long: bool,
    pub data: Vec<u8>,
    /// The stream ended before the tag's declared length; `data` holds what
    /// there was.
    pub truncated: bool,
}

impl TagRecord {
    /// Where `data` starts in the uncompressed file.
    pub fn data_offset(&self) -> usize {
        self.offset + if self.long { 6 } else { 2 }
    }
}

enum Body {
    Raw,
    Zlib { d: Box<Decompress>, ended: bool, scratch: Vec<u8> },
    Lzma(Option<Box<Stream<Vec<u8>>>>),
}

pub struct StreamDecoder {
    /// Bytes of the file's start, held until the prefix is complete.
    prefix: Vec<u8>,
    body: Option<Body>,
    compression: Compression,
    version: u8,
    uncompressed_len: u32,
    /// Most body bytes to accept (declared length minus the 8 prefix bytes);
    /// `None` for FWS, which is taken as it comes.
    limit: Option<u64>,
    produced: u64,
    buf: Vec<u8>,
    cursor: usize,
    drained: usize,
    retain_body: bool,
    header: Option<Header>,
    bytes_in: usize,
    finished: bool,
    done: bool,
    error: Option<SwfError>,
}

impl Default for StreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamDecoder {
    pub fn new() -> Self {
        StreamDecoder {
            prefix: Vec::new(),
            body: None,
            compression: Compression::None,
            version: 0,
            uncompressed_len: 0,
            limit: None,
            produced: 0,
            buf: Vec::new(),
            cursor: 0,
            drained: 0,
            retain_body: false,
            header: None,
            bytes_in: 0,
            finished: false,
            done: false,
            error: None,
        }
    }

    /// Compressed (as received) bytes pushed so far.
    pub fn bytes_in(&self) -> usize {
        self.bytes_in
    }

    pub fn header(&self) -> Option<&Header> {
        self.header.as_ref()
    }

    /// Feeds the next chunk of the file. Once this returns an error the
    /// decoder keeps returning it.
    pub fn push(&mut self, chunk: &[u8]) -> Result<()> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        self.bytes_in += chunk.len();
        let r = self.push_inner(chunk);
        if let Err(e) = &r {
            self.error = Some(e.clone());
        }
        r
    }

    fn push_inner(&mut self, chunk: &[u8]) -> Result<()> {
        if self.body.is_some() {
            self.feed(chunk)?;
        } else {
            self.prefix.extend_from_slice(chunk);
            self.try_start()?;
        }
        self.try_header()
    }

    /// Reads the 8-byte prefix (and ZWS's 9 extra bytes) once buffered, then
    /// hands everything after it to the body decoder.
    fn try_start(&mut self) -> Result<()> {
        if self.prefix.len() < 8 {
            return Ok(());
        }
        let sig = [self.prefix[0], self.prefix[1], self.prefix[2]];
        let compression = match &sig {
            b"FWS" => Compression::None,
            b"CWS" => Compression::Zlib,
            b"ZWS" => Compression::Lzma,
            _ => return Err(SwfError::BadSignature(sig)),
        };
        let len = u32::from_le_bytes([self.prefix[4], self.prefix[5], self.prefix[6], self.prefix[7]]);
        let head = if compression == Compression::Lzma { 8 + 9 } else { 8 };
        if self.prefix.len() < head {
            return Ok(());
        }
        if len < 8 {
            return Err(SwfError::Invalid("declared length shorter than the header"));
        }
        self.compression = compression;
        self.version = self.prefix[3];
        self.uncompressed_len = len;
        let rest = self.prefix[head..].to_vec();
        let body = match compression {
            Compression::None => Body::Raw,
            Compression::Zlib => {
                self.limit = Some(u64::from(len) - 8);
                Body::Zlib { d: Box::new(Decompress::new(true)), ended: false, scratch: vec![0; 16 * 1024] }
            }
            Compression::Lzma => {
                let limit = u64::from(len) - 8;
                self.limit = Some(limit);
                let mut s = Stream::new_with_options(
                    &Options {
                        unpacked_size: UnpackedSize::UseProvided(Some(limit)),
                        memlimit: Some(LZMA_MEM_LIMIT),
                        allow_incomplete: true,
                    },
                    Vec::new(),
                );
                // Standard 13-byte header: the 5 property bytes, then the
                // length as u64. (`UseProvided` wants the 8 length bytes
                // absent, so only the properties go in.)
                write_lzma(&mut s, &self.prefix[12..17])?;
                Body::Lzma(Some(Box::new(s)))
            }
        };
        self.prefix = Vec::new();
        self.body = Some(body);
        self.feed(&rest)
    }

    /// Room left under the declared length.
    fn room(&self) -> usize {
        match self.limit {
            Some(l) => usize::try_from(l.saturating_sub(self.produced)).unwrap_or(usize::MAX),
            None => usize::MAX,
        }
    }

    fn add_output(&mut self, out: &[u8]) {
        let take = out.len().min(self.room());
        self.buf.extend_from_slice(&out[..take]);
        self.produced += take as u64;
    }

    fn feed(&mut self, mut input: &[u8]) -> Result<()> {
        let Some(mut body) = self.body.take() else {
            return Ok(());
        };
        let r = self.feed_body(&mut body, &mut input);
        self.body = Some(body);
        r
    }

    fn feed_body(&mut self, body: &mut Body, input: &mut &[u8]) -> Result<()> {
        match body {
            Body::Raw => {
                self.add_output(input);
                Ok(())
            }
            Body::Zlib { d, ended, scratch } => {
                while !*ended && !input.is_empty() && self.room() > 0 {
                    // Keep calling while a call fills the scratch space: the
                    // decompressor may still hold output after the input is
                    // used up.
                    let (bi, bo) = (d.total_in(), d.total_out());
                    let status = d
                        .decompress(input, scratch, FlushDecompress::None)
                        .map_err(|e| SwfError::Zlib(e.to_string()))?;
                    let used = (d.total_in() - bi) as usize;
                    let made = (d.total_out() - bo) as usize;
                    *input = &input[used..];
                    self.add_output(&scratch[..made]);
                    if status == Status::StreamEnd {
                        *ended = true;
                    } else if used == 0 && made == 0 {
                        // No progress is possible: stop rather than spin.
                        break;
                    }
                    if input.is_empty() && made == scratch.len() {
                        drain_pending(d, scratch, |o| self.add_output(o))?;
                    }
                }
                Ok(())
            }
            Body::Lzma(s) => {
                if let Some(s) = s {
                    if self.room() > 0 && !input.is_empty() {
                        write_lzma(s, input)?;
                    }
                    if let Some(out) = s.get_output_mut() {
                        let out = std::mem::take(out);
                        self.add_output(&out);
                    }
                }
                Ok(())
            }
        }
    }

    fn try_header(&mut self) -> Result<()> {
        if self.header.is_some() {
            return Ok(());
        }
        let mut r = Reader::new(&self.buf[self.cursor..], self.version);
        let parsed = (|| {
            let stage = Rect::read(&mut r)?;
            let frame_rate = r.fixed8()?;
            let frame_count = r.u16()?;
            Ok::<_, SwfError>((stage, frame_rate, frame_count))
        })();
        match parsed {
            Ok((stage, frame_rate, frame_count)) => {
                self.cursor += r.pos();
                self.header = Some(Header {
                    compression: self.compression,
                    version: self.version,
                    uncompressed_len: self.uncompressed_len,
                    stage,
                    frame_rate,
                    frame_count,
                });
                Ok(())
            }
            Err(SwfError::Eof) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Keep the decoded body for AS3 LoaderInfo.bytes. Call on the first
    /// FileAttributes tag, before the decoder can discard any body data.
    pub fn retain_body(&mut self) {
        self.retain_body = true;
    }

    /// The decoded body is not needed after all: stop keeping it.
    pub fn release_body(&mut self) {
        self.retain_body = false;
        self.drain_read();
        self.buf.shrink_to_fit();
    }

    /// Every tag has been read: free the decompressor and, unless it was
    /// asked to stay, the body.
    pub fn close(&mut self) {
        if self.finished {
            self.body = Some(Body::Raw);
            self.done = true;
            if !self.retain_body {
                self.drain_read();
                self.buf = Vec::new();
            }
        }
    }

    fn drain_read(&mut self) {
        self.buf.drain(..self.cursor);
        self.drained += self.cursor;
        self.cursor = 0;
    }

    /// Snapshot the bytes available so far as an uncompressed SWF.
    pub fn uncompressed_bytes(&self) -> Option<Vec<u8>> {
        let h = self.header.as_ref()?;
        if self.drained != 0 {
            return None;
        }
        let mut bytes = Vec::with_capacity(8 + self.buf.len());
        bytes.extend_from_slice(b"FWS");
        bytes.push(h.version);
        bytes.extend_from_slice(&h.uncompressed_len.to_le_bytes());
        bytes.extend_from_slice(&self.buf);
        Some(bytes)
    }

    /// The next complete tag, or `None` until more bytes come (or after the
    /// End tag). Needs the header to have parsed first.
    pub fn next_tag(&mut self) -> Option<TagRecord> {
        if self.done || self.header.is_none() {
            return None;
        }
        if !self.retain_body && self.cursor >= DRAIN_AT {
            self.drain_read();
        }
        let avail = &self.buf[self.cursor..];
        let (code, hdr, len) = parse_tag_header(avail)?;
        let offset = 8 + self.drained + self.cursor;
        let have = avail.len() - hdr;
        let (take, truncated) = if have >= len {
            (len, false)
        } else if self.finished {
            (have, true)
        } else {
            return None;
        };
        let data = avail[hdr..hdr + take].to_vec();
        self.cursor += hdr + take;
        if code == 0 || truncated {
            self.done = true;
        }
        Some(TagRecord { code, offset, long: hdr == 6, data, truncated })
    }

    /// Call once the last chunk is in. Tags still buffered, including a
    /// final truncated one, come from `next_tag` afterwards. A broken
    /// compressed stream is an error; one that merely ends early is not
    /// (the cut-off tag is reported as `truncated`).
    pub fn finish(&mut self) -> Result<()> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        if self.finished {
            return Ok(());
        }
        let r = self.finish_inner();
        match &r {
            Ok(()) => self.finished = true,
            Err(e) => self.error = Some(e.clone()),
        }
        r
    }

    fn finish_inner(&mut self) -> Result<()> {
        if self.body.is_none() {
            return Err(SwfError::Eof);
        }
        if let Some(Body::Lzma(s)) = &mut self.body {
            if let Some(s) = s.take() {
                let out = s.finish().map_err(|e| SwfError::Lzma(e.to_string()))?;
                self.add_output(&out);
            }
        }
        self.try_header()?;
        if self.header.is_none() {
            return Err(SwfError::Eof);
        }
        Ok(())
    }
}

/// Empties what a zlib stream still holds after its input ran out.
fn drain_pending(
    d: &mut Decompress,
    scratch: &mut [u8],
    mut sink: impl FnMut(&[u8]),
) -> Result<()> {
    loop {
        let bo = d.total_out();
        let status = d
            .decompress(&[], scratch, FlushDecompress::None)
            .map_err(|e| SwfError::Zlib(e.to_string()))?;
        let made = (d.total_out() - bo) as usize;
        sink(&scratch[..made]);
        if status == Status::StreamEnd || made < scratch.len() {
            return Ok(());
        }
    }
}

/// `write_all`, but a zero-byte write (the stream has all it wants) ends the
/// loop instead of being an error.
fn write_lzma(s: &mut Stream<Vec<u8>>, mut input: &[u8]) -> Result<()> {
    while !input.is_empty() {
        let n = s.write(input).map_err(lzma_err)?;
        if n == 0 {
            break;
        }
        input = &input[n..];
    }
    Ok(())
}

fn lzma_err(e: std::io::Error) -> SwfError {
    SwfError::Lzma(e.to_string())
}

/// `(code, header length, body length)` if the tag header is fully there.
fn parse_tag_header(buf: &[u8]) -> Option<(u16, usize, usize)> {
    let h = u16::from_le_bytes([*buf.first()?, *buf.get(1)?]);
    let code = h >> 6;
    let short = usize::from(h & 0x3f);
    if short == 0x3f {
        let l = buf.get(2..6)?;
        Some((code, 6, u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize))
    } else {
        Some((code, 2, short))
    }
}

/// Tags from a complete buffer (a DefineSprite body, say). `base_offset` is
/// added to each tag's offset. Stops after an End tag or the end of the data;
/// a final tag cut short is returned with `truncated` set, and a cut-off tag
/// header is an `Eof` error.
pub fn tag_records(
    data: &[u8],
    base_offset: usize,
) -> impl Iterator<Item = Result<TagRecord>> + '_ {
    let mut pos = 0usize;
    let mut done = false;
    std::iter::from_fn(move || {
        if done || pos >= data.len() {
            return None;
        }
        let avail = &data[pos..];
        let Some((code, hdr, len)) = parse_tag_header(avail) else {
            done = true;
            return Some(Err(SwfError::Eof));
        };
        let have = avail.len() - hdr;
        let truncated = have < len;
        let take = len.min(have);
        let rec = TagRecord {
            code,
            offset: base_offset + pos,
            long: hdr == 6,
            data: avail[hdr..hdr + take].to_vec(),
            truncated,
        };
        pos += hdr + take;
        if code == 0 || truncated {
            done = true;
        }
        Some(Ok(rec))
    })
}

//! Bitmap characters: lossless decoding in Rust, JPEG fix-ups before the
//! browser decodes, and the JPEG3 alpha merge after.

use std::cell::{Cell, RefCell};
use std::io::Read;
use std::rc::Rc;

use crate::library::CharacterId;

/// RGBA8 pixels with premultiplied alpha, rows top to bottom.
#[derive(Debug, Clone)]
pub struct Rgba8Image {
    pub width: u32,
    pub height: u32,
    pub premultiplied: Vec<u8>,
}

/// Decodes JPEG (and PNG or GIF, which DefineBitsJPEG2/3 may hold) off the
/// core: in the browser, `createImageBitmap`. Results come back through
/// `poll`, premultiplied; a 0x0 image means the decode failed.
pub trait ImageDecoder {
    /// `jpeg` is ready for a standard decoder (tables glued in, bogus
    /// EOI/SOI removed). `alpha` is the inflated DefineBitsJPEG3 alpha plane:
    /// the decoder calls `merge_alpha` on its result.
    fn decode_jpeg(&mut self, id: CharacterId, jpeg: Vec<u8>, alpha: Option<Vec<u8>>);
    fn poll(&mut self) -> Vec<(CharacterId, Rgba8Image)>;
}

/// A decoder that never produces anything (native tools, tests of the
/// timeline without images).
#[derive(Debug, Default)]
pub struct NullImageDecoder;

impl ImageDecoder for NullImageDecoder {
    fn decode_jpeg(&mut self, _: CharacterId, _: Vec<u8>, _: Option<Vec<u8>>) {}
    fn poll(&mut self) -> Vec<(CharacterId, Rgba8Image)> {
        Vec::new()
    }
}

#[derive(Debug)]
enum Data {
    Jpeg { data: Vec<u8>, alpha_zlib: Option<Vec<u8>> },
    Lossless { version: u8, format: u8, palette: u16, zlib: Vec<u8> },
}

#[derive(Debug, Clone)]
pub enum BitmapState {
    Undecoded,
    Pending,
    Ready(Rc<Rgba8Image>),
    /// The renderer's texture has the only copy.
    Uploaded,
    Failed,
}

/// One bitmap character. Pixels are decoded the first time it is shown.
#[derive(Debug)]
pub struct BitmapSource {
    pub id: CharacterId,
    /// From the tag or the image header; 0 when unknown until decoded.
    pub width: Cell<u32>,
    pub height: Cell<u32>,
    data: RefCell<Option<Data>>,
    state: RefCell<BitmapState>,
}

impl BitmapSource {
    pub fn jpeg(id: CharacterId, data: Vec<u8>, alpha_zlib: Option<Vec<u8>>) -> BitmapSource {
        let data = strip_bogus_header(data);
        let (w, h) = image_size(&data).unwrap_or((0, 0));
        BitmapSource {
            id,
            width: Cell::new(w),
            height: Cell::new(h),
            data: RefCell::new(Some(Data::Jpeg { data, alpha_zlib })),
            state: RefCell::new(BitmapState::Undecoded),
        }
    }

    pub fn lossless(
        id: CharacterId,
        version: u8,
        format: u8,
        width: u16,
        height: u16,
        palette: u16,
        zlib: Vec<u8>,
    ) -> BitmapSource {
        BitmapSource {
            id,
            width: Cell::new(width as u32),
            height: Cell::new(height as u32),
            data: RefCell::new(Some(Data::Lossless { version, format, palette, zlib })),
            state: RefCell::new(BitmapState::Undecoded),
        }
    }

    /// A bitmap whose pixels are already known.
    pub fn ready(id: CharacterId, image: Rgba8Image) -> BitmapSource {
        BitmapSource::shared(id, Rc::new(image))
    }

    /// The same on pixels another bitmap has too, until one is changed.
    pub fn shared(id: CharacterId, image: Rc<Rgba8Image>) -> BitmapSource {
        BitmapSource {
            id,
            width: Cell::new(image.width),
            height: Cell::new(image.height),
            data: RefCell::new(None),
            state: RefCell::new(BitmapState::Ready(image)),
        }
    }

    pub fn state(&self) -> BitmapState {
        self.state.borrow().clone()
    }

    /// The pixels, if they are in or can be had on the spot (lossless).
    pub fn image(&self) -> Option<Rc<Rgba8Image>> {
        self.unpack();
        match &*self.state.borrow() {
            BitmapState::Ready(i) => Some(i.clone()),
            _ => None,
        }
    }

    /// Changes the pixels in place (BitmapData). False before they are in.
    pub fn edit(&self, f: impl FnOnce(&mut Rgba8Image)) -> bool {
        match &mut *self.state.borrow_mut() {
            BitmapState::Ready(i) => {
                f(Rc::make_mut(i));
                true
            }
            _ => false,
        }
    }

    /// Decodes a lossless picture that nothing has yet.
    fn unpack(&self) {
        if !matches!(&*self.state.borrow(), BitmapState::Undecoded) {
            return;
        }
        let mut data = self.data.borrow_mut();
        let next = match &*data {
            Some(Data::Jpeg { .. }) => return,
            Some(Data::Lossless { version, format, palette, zlib }) => {
                decode_lossless(*version, *format, self.width.get(), self.height.get(), *palette, zlib)
            }
            None => None,
        };
        *data = None;
        *self.state.borrow_mut() = next.map_or(BitmapState::Failed, |img| BitmapState::Ready(Rc::new(img)));
    }

    /// Starts decoding if nothing has yet: lossless now, JPEG through the
    /// decoder. Returns true once pixels (or a final failure) are in.
    pub fn request(&self, decoder: &mut dyn ImageDecoder) -> bool {
        self.unpack();
        match &*self.state.borrow() {
            BitmapState::Ready(_) | BitmapState::Uploaded | BitmapState::Failed => return true,
            BitmapState::Pending => return false,
            BitmapState::Undecoded => {}
        }
        if let Some(Data::Jpeg { data, alpha_zlib }) = self.data.borrow_mut().take() {
            let alpha = alpha_zlib.and_then(|z| inflate(&z));
            decoder.decode_jpeg(self.id, data, alpha);
            *self.state.borrow_mut() = BitmapState::Pending;
        }
        false
    }

    /// `request` for a picture that may never show: one that needs no
    /// waiting for is left until it is drawn.
    pub fn prefetch(&self, decoder: &mut dyn ImageDecoder) -> bool {
        matches!(&*self.data.borrow(), Some(Data::Lossless { .. })) || self.request(decoder)
    }

    /// The renderer has the pixels: lets this copy go.
    pub fn uploaded(&self) {
        let mut s = self.state.borrow_mut();
        if matches!(*s, BitmapState::Ready(_)) {
            *s = BitmapState::Uploaded;
        }
    }

    /// Takes a decoder result, or pixels read back from the renderer.
    pub fn deliver(&self, image: Rgba8Image) {
        if image.width == 0 || image.height == 0 {
            *self.state.borrow_mut() = BitmapState::Failed;
            return;
        }
        self.width.set(image.width);
        self.height.set(image.height);
        *self.state.borrow_mut() = BitmapState::Ready(Rc::new(image));
    }
}

fn inflate(z: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(z.len() * 4);
    let mut d = flate2::read::ZlibDecoder::new(z);
    match d.read_to_end(&mut out) {
        Ok(_) => Some(out),
        // Keep what came out of a stream that is cut short.
        Err(_) if !out.is_empty() => Some(out),
        Err(_) => None,
    }
}

/// DefineBitsLossless (v1, opaque) and DefineBitsLossless2 (v2,
/// premultiplied alpha). Formats 3 (palette, rows padded to 4 bytes), 4
/// (15-bit, rows padded to 4 bytes) and 5 (32-bit ARGB).
pub fn decode_lossless(version: u8, format: u8, w: u32, h: u32, palette: u16, zlib: &[u8]) -> Option<Rgba8Image> {
    if w == 0 || h == 0 || w > 8191 || h > 8191 {
        return None;
    }
    let data = inflate(zlib)?;
    let alpha = version >= 2;
    let n = (w * h) as usize;
    let mut out = vec![0u8; n * 4];
    let get = |i: usize| data.get(i).copied().unwrap_or(0);
    match format {
        3 => {
            let entry = if alpha { 4 } else { 3 };
            let count = palette as usize;
            let mut pal = Vec::with_capacity(count);
            for i in 0..count {
                let o = i * entry;
                let a = if alpha { get(o + 3) } else { 255 };
                pal.push([get(o), get(o + 1), get(o + 2), a]);
            }
            let base = count * entry;
            let stride = (w as usize + 3) & !3;
            let missing = if alpha { [0, 0, 0, 0] } else { [0, 0, 0, 255] };
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let idx = get(base + y * stride + x) as usize;
                    let c = pal.get(idx).copied().unwrap_or(missing);
                    let o = (y * w as usize + x) * 4;
                    out[o..o + 4].copy_from_slice(&c);
                }
            }
        }
        4 => {
            let stride = (w as usize * 2 + 3) & !3;
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let i = y * stride + x * 2;
                    let v = u16::from_be_bytes([get(i), get(i + 1)]);
                    let c = |s: u16| (((v >> s) & 0x1f) * 255 / 31) as u8;
                    let o = (y * w as usize + x) * 4;
                    out[o..o + 4].copy_from_slice(&[c(10), c(5), c(0), 255]);
                }
            }
        }
        5 => {
            // Pixels missing from a short stream count as zeros.
            for (o, p) in out.chunks_exact_mut(4).zip(data.chunks_exact(4)) {
                o.copy_from_slice(&[p[1], p[2], p[3], if alpha { p[0] } else { 255 }]);
            }
            let whole = data.len() / 4;
            for i in whole..n {
                let o = i * 4;
                let a = if alpha { get(o) } else { 255 };
                out[o..o + 4].copy_from_slice(&[get(o + 1), get(o + 2), get(o + 3), a]);
            }
        }
        _ => return None,
    }
    if alpha {
        // Premultiplied storage: colour can never exceed alpha.
        for p in out.chunks_exact_mut(4) {
            let a = p[3];
            p[0] = p[0].min(a);
            p[1] = p[1].min(a);
            p[2] = p[2].min(a);
        }
    }
    Some(Rgba8Image { width: w, height: h, premultiplied: out })
}

/// Combines a decoded JPEG (opaque RGBA) with its DefineBitsJPEG3 alpha
/// plane. Flash stores JPEG3 colour already premultiplied, and clamps it to
/// the alpha for files that did not; this does the same, as Ruffle does.
/// A plane of the wrong size is ignored.
pub fn merge_alpha(image: &mut Rgba8Image, alpha: &[u8]) {
    let n = (image.width * image.height) as usize;
    if alpha.len() != n {
        return;
    }
    for (p, &a) in image.premultiplied.chunks_exact_mut(4).zip(alpha) {
        p[0] = p[0].min(a);
        p[1] = p[1].min(a);
        p[2] = p[2].min(a);
        p[3] = a;
    }
}

/// Draws pixel `s` on pixel `d` (both premultiplied) with a blend mode, as
/// the renderer's composite does.
pub fn composite(mode: flint_swf::BlendMode, d: &mut [u8], s: &[u8]) {
    use flint_swf::BlendMode as B;
    let (sa, da) = (s[3] as i32, d[3] as i32);
    let div = |v: i32| (v + 127) / 255;
    // What of each shows where the other is not, plus the blended overlap.
    for i in 0..3 {
        let (sc, dc) = (s[i] as i32, d[i] as i32);
        let over = sc + div(dc * (255 - sa));
        let apart = div(sc * (255 - da)) + div(dc * (255 - sa));
        let hard = |test: bool| {
            apart + if test { div(2 * sc * dc) } else { div(sa * da) - div(2 * (da - dc) * (sa - sc)) }
        };
        let v = match mode {
            B::Multiply => apart + div(sc * dc),
            B::Screen => sc + dc - div(sc * dc),
            B::Lighten => apart + div((sc * da).max(dc * sa)),
            B::Darken => apart + div((sc * da).min(dc * sa)),
            B::Difference => sc + dc - 2 * div((sc * da).min(dc * sa)),
            B::Add => sc + dc,
            B::Subtract => dc - sc,
            B::Invert => div((da - dc) * sa) + div(dc * (255 - sa)),
            B::Alpha => div(dc * sa),
            B::Erase => div(dc * (255 - sa)),
            B::Overlay => hard(2 * dc <= da),
            B::HardLight => hard(2 * sc <= sa),
            _ => over,
        };
        d[i] = v.clamp(0, 255) as u8;
    }
    d[3] = match mode {
        B::Alpha => div(da * sa),
        B::Erase => div(da * (255 - sa)),
        B::Invert => da,
        _ => sa + div(da * (255 - sa)),
    }
    .clamp(0, 255) as u8;
    for i in 0..3 {
        d[i] = d[i].min(d[3]);
    }
}

/// Premultiplies straight RGBA in place.
pub fn premultiply(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a < 255 {
            p[0] = ((p[0] as u32 * a + 127) / 255) as u8;
            p[1] = ((p[1] as u32 * a + 127) / 255) as u8;
            p[2] = ((p[2] as u32 * a + 127) / 255) as u8;
        }
    }
}

/// DefineBits: JPEGTables' data without its trailing EOI, then the image
/// without its leading SOI.
pub fn glue_tables(jpeg: &[u8], tables: Option<&[u8]>) -> Vec<u8> {
    let Some(tables) = tables.filter(|t| t.len() >= 2) else {
        return jpeg.to_vec();
    };
    let tables = strip_bogus_header(tables.to_vec());
    let tables = tables.strip_suffix(&[0xff, 0xd9]).unwrap_or(&tables);
    let image = strip_bogus_header(jpeg.to_vec());
    let image = image.strip_prefix(&[0xff, 0xd8]).unwrap_or(&image);
    let mut out = Vec::with_capacity(tables.len() + image.len());
    out.extend_from_slice(tables);
    out.extend_from_slice(image);
    out
}

/// Removes the `FF D9 FF D8` (EOI then SOI) pair pre-SWF8 encoders wrote:
/// at the very start, or anywhere among the markers before the first SOF0.
pub fn strip_bogus_header(data: Vec<u8>) -> Vec<u8> {
    if data.starts_with(&[0xff, 0xd9, 0xff, 0xd8]) {
        return data[4..].to_vec();
    }
    if !data.starts_with(&[0xff, 0xd8]) {
        return data;
    }
    let mut pos = 0usize;
    while pos + 4 <= data.len() {
        let m = &data[pos..pos + 4];
        if m[0] != 0xff {
            break;
        }
        match m[1] {
            0xd9 if m[2] == 0xff && m[3] == 0xd8 => {
                let mut out = Vec::with_capacity(data.len() - 4);
                out.extend_from_slice(&data[..pos]);
                out.extend_from_slice(&data[pos + 4..]);
                return out;
            }
            0xc0 => break,
            0xd8 | 0xd9 | 0xd0..=0xd7 | 0x01 => pos += 2,
            _ => pos += 2 + u16::from_be_bytes([m[2], m[3]]) as usize,
        }
    }
    data
}

/// Width and height from a JPEG SOF, a PNG IHDR or a GIF screen header.
pub fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) && data.len() >= 24 {
        let w = u32::from_be_bytes(data[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(data[20..24].try_into().ok()?);
        return Some((w, h));
    }
    if data.starts_with(b"GIF8") && data.len() >= 10 {
        return Some((u16::from_le_bytes([data[6], data[7]]) as u32, u16::from_le_bytes([data[8], data[9]]) as u32));
    }
    let mut pos = 0usize;
    while pos + 4 <= data.len() {
        if data[pos] != 0xff {
            pos += 1;
            continue;
        }
        let m = data[pos + 1];
        match m {
            0xd8 | 0xd9 | 0xd0..=0xd7 | 0x01 | 0xff => pos += 2,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                if pos + 9 > data.len() {
                    return None;
                }
                let h = u16::from_be_bytes([data[pos + 5], data[pos + 6]]) as u32;
                let w = u16::from_be_bytes([data[pos + 7], data[pos + 8]]) as u32;
                return Some((w, h));
            }
            _ => pos += 2 + u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize,
        }
    }
    None
}

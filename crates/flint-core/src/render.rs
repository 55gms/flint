//! What the core asks a renderer to draw: a `CommandList` per frame, and
//! the `RenderBackend` trait that draws it.

use flint_swf::{BlendMode, Filter, Rgb};

use crate::bitmap::Rgba8Image;
use crate::display::NodeId;
use crate::library::ShapeDef;
use crate::Quality;

pub use crate::geom::{Bounds as Rect, ColorTransform, Matrix};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeHandle(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BitmapHandle(pub u32);

/// The canvas backing store, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width_px: u32,
    pub height_px: u32,
    pub dpr: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Viewport { width_px: 1, height_px: 1, dpr: 1.0 }
    }
}

/// Scale buckets: a shape is tessellated once per power of two of its
/// on-screen scale. `bucket` in `DrawShape` stores the exponent plus
/// `BUCKET_BIAS`, so 0..=10 covers 2^-4..=2^6.
pub const BUCKET_BIAS: i32 = 4;
pub const BUCKET_MIN: i32 = -4;
pub const BUCKET_MAX: i32 = 6;

/// The bucket for a shape drawn at `scale` device pixels per shape pixel.
pub fn bucket_for(scale: f32) -> u8 {
    let e = if scale.is_finite() && scale > 0.0 { scale.log2().round() as i32 } else { 0 };
    (e.clamp(BUCKET_MIN, BUCKET_MAX) + BUCKET_BIAS) as u8
}

/// The scale a bucket is tessellated for.
pub fn bucket_scale(bucket: u8) -> f32 {
    2f32.powi(bucket as i32 - BUCKET_BIAS)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// `transform` maps the shape's twips to device pixels.
    DrawShape { shape: ShapeHandle, bucket: u8, transform: Matrix, cxform: ColorTransform },
    /// `transform` maps bitmap pixels times 20 (twips) to device pixels.
    DrawBitmap { bitmap: BitmapHandle, transform: Matrix, cxform: ColorTransform, smoothed: bool },
    /// Draws that follow, up to `ActivateMask`, are the mask's shape.
    PushMask,
    /// Draws that follow are clipped to the mask.
    ActivateMask,
    /// Draws that follow, up to `PopMask`, repeat the mask's shape to take
    /// it off the stencil.
    DeactivateMask,
    PopMask,
    /// Draws up to `PopBlend` go to a layer composited with this mode.
    PushBlend(BlendMode),
    PopBlend,
    /// Draws up to `PopLayer` go to an offscreen layer covering `bounds`
    /// (device pixels), which is filtered and then composited. Filter sizes
    /// and distances are already in device pixels. A layer with a
    /// `cache_key` is kept and reused until `DropCache` names its key.
    PushLayer { filters: Vec<Filter>, bounds: Rect, cache_key: Option<NodeId> },
    PopLayer,
    /// The cached layer of this node is stale.
    DropCache(NodeId),
}

#[derive(Debug, Clone, Default)]
pub struct CommandList {
    pub background: Rgb,
    pub viewport: Viewport,
    /// The stage's rectangle on the canvas, device pixels; outside it is black.
    pub stage: Rect,
    pub commands: Vec<Command>,
}

/// A registered bitmap's handle and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitmapInfo {
    pub handle: BitmapHandle,
    pub width: u32,
    pub height: u32,
}

/// Bitmaps a shape's fills refer to, by their id in the shape's SWF.
pub trait BitmapLookup {
    fn bitmap(&self, id: u16) -> Option<BitmapInfo>;
}

/// Edits to an existing premultiplied bitmap. Coordinates are in pixels.
/// A missing blend mode replaces the affected pixels, including their alpha.
pub enum BitmapOp<'a> {
    Fill([u8; 4]),
    Blit {
        source: BitmapHandle,
        transform: Matrix,
        color: ColorTransform,
        smooth: bool,
        blend: Option<BlendMode>,
    },
    Draw(&'a CommandList),
    Filter {
        source: BitmapHandle,
        rect: [i32; 4],
        dest: (i32, i32),
        padding: (u32, u32),
        filter: &'a Filter,
        opaque: bool,
    },
}

/// Values match the comparison selectors in the threshold shader.
#[derive(Clone, Copy)]
#[repr(i32)]
pub enum Comparison {
    Less, LessEqual, Greater, GreaterEqual, Equal, NotEqual,
}

pub struct Threshold {
    pub source: BitmapHandle,
    pub rect: [i32; 4],
    pub offset: (i32, i32),
    pub op: Comparison,
    pub threshold: u32,
    pub mask: u32,
    pub color: [u8; 4],
    pub copy: bool,
    pub opaque: bool,
}

pub trait RenderBackend {
    /// Replace matching pixels and return their number, or fall back to the CPU.
    fn threshold_bitmap(&mut self, _dest: BitmapHandle, _op: Threshold) -> Option<u32> {
        None
    }

    /// On success the texture owns the latest pixels until read_bitmap.
    fn edit_bitmap(&mut self, _dest: BitmapHandle, _clip: [i32; 4], _op: BitmapOp<'_>) -> bool {
        false
    }
    fn read_bitmap(&mut self, _bitmap: BitmapHandle, _out: &mut Rgba8Image) -> bool {
        false
    }

    /// Keeps a shape's geometry; tessellation happens per scale bucket the
    /// first time a bucket is drawn. Bitmap fills whose bitmap `library`
    /// does not have are left out.
    fn register_shape(&mut self, shape: &ShapeDef, library: &dyn BitmapLookup) -> ShapeHandle;
    fn register_bitmap(&mut self, image: &Rgba8Image) -> BitmapHandle;
    fn submit(&mut self, list: &CommandList);
    fn resize(&mut self, width_px: u32, height_px: u32);
    /// Frees a shape the core no longer draws (morph ratios leaving the
    /// cache, shapes registered before their bitmaps arrived).
    fn release_shape(&mut self, _shape: ShapeHandle) {}
    /// Frees a bitmap whose pixels changed or whose BitmapData is gone.
    fn release_bitmap(&mut self, _bitmap: BitmapHandle) {}
    /// New pixels for a bitmap of the same size, which shapes filled with it
    /// show too. False when the backend cannot: register it again.
    fn update_bitmap(&mut self, _bitmap: BitmapHandle, _image: &Rgba8Image) -> bool {
        false
    }
    /// Draws a list on a transparent image of the list's viewport size and
    /// reads it back (BitmapData.draw). `None` when the backend cannot.
    fn draw_to_image(&mut self, _list: &CommandList) -> Option<Rgba8Image> {
        None
    }
    /// Goes on with work that was put off while `more` says there is time.
    fn idle(&mut self, _more: &mut dyn FnMut() -> bool) {}
    fn set_quality(&mut self, _quality: Quality) {}
}

/// A backend that draws nothing (native tools, headless stats).
#[derive(Debug, Default)]
pub struct NullBackend {
    next: u32,
}

impl RenderBackend for NullBackend {
    fn register_shape(&mut self, _: &ShapeDef, _: &dyn BitmapLookup) -> ShapeHandle {
        self.next += 1;
        ShapeHandle(self.next)
    }
    fn register_bitmap(&mut self, _: &Rgba8Image) -> BitmapHandle {
        self.next += 1;
        BitmapHandle(self.next)
    }
    fn submit(&mut self, _: &CommandList) {}
    fn resize(&mut self, _: u32, _: u32) {}
}

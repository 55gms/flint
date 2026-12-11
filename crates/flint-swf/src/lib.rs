//! Flint SWF parser.

pub mod error;
pub mod read;
pub mod stream;
pub mod types;

pub use error::SwfError;
pub use read::{BitReader, Reader, SwfStr};
pub use types::{
    BlendMode, ColorTransform, Filter, Gradient, Matrix, Rect, Rgb, Rgba, Twips,
};
pub use stream::{Compression, Header, StreamDecoder, TagRecord, tag_records};

//! Flint SWF parser.

pub mod abc;
pub mod avm1;
pub mod error;
pub mod read;
pub mod stream;
pub mod tag;
pub mod tags;
pub mod types;

pub use error::SwfError;
pub use read::{BitReader, Reader, SwfStr};
pub use types::{
    BlendMode, ColorTransform, Filter, Gradient, Matrix, Rect, Rgb, Rgba, SoundInfo, Twips,
};
pub use stream::{Compression, Header, StreamDecoder, TagRecord, tag_records};
pub use tag::{Tag, parse_tag, tag_name};
pub use tags::button::{Button, ButtonAction, ButtonRecord};
pub use tags::display::{ClipAction, PlaceAction, PlaceObject};
pub use tags::text::{EditText, Font, Glyph, Text, TextLayout, TextRecord};
pub use tags::shape::{
    FillStyle, LineStyle, MorphShape, Shape, ShapeRecord, ShapeStyles, read_shape, read_shape_records,
};
pub use avm1::{ALL_ACTION_NAMES, Action, CatchVar, PushValue, action_name, decode_actions};
pub use abc::{ALL_OP_NAMES, AbcFile, Op, decode_ops, op_name, parse_abc};

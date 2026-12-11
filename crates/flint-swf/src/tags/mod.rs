//! Parsers for tag bodies, one module per tag family. `crate::tag::parse_tag`
//! picks the parser from the tag code.

pub(crate) mod bitmap;
pub mod button;
pub(crate) mod control;
pub mod display;
pub(crate) mod media;
pub mod shape;
pub mod text;

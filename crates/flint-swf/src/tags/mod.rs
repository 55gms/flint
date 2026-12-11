//! Parsers for tag bodies, one module per tag family. `crate::tag::parse_tag`
//! picks the parser from the tag code.

pub mod button;
pub(crate) mod control;
pub mod display;

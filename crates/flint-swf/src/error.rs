//! Errors returned by every parser in this crate. Bad input is always an
//! `Err`, never a panic.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwfError {
    /// A read went past the end of the available data.
    Eof,
    /// The first three bytes were not `FWS`, `CWS` or `ZWS`.
    BadSignature([u8; 3]),
    /// The zlib stream was corrupt.
    Zlib(String),
    /// The LZMA stream was corrupt.
    Lzma(String),
    /// A value that cannot be valid.
    Invalid(&'static str),
    /// A value this parser does not know (an unknown filter id, say).
    Unknown { what: &'static str, value: u32 },
}

impl fmt::Display for SwfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SwfError::Eof => write!(f, "unexpected end of data"),
            SwfError::BadSignature(s) => write!(f, "bad SWF signature {:02x?}", s),
            SwfError::Zlib(e) => write!(f, "zlib error: {e}"),
            SwfError::Lzma(e) => write!(f, "lzma error: {e}"),
            SwfError::Invalid(what) => write!(f, "invalid data: {what}"),
            SwfError::Unknown { what, value } => write!(f, "unknown {what} {value}"),
        }
    }
}

impl std::error::Error for SwfError {}

pub type Result<T> = std::result::Result<T, SwfError>;

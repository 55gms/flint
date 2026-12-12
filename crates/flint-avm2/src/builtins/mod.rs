//! The classes that need nothing but the VM.

pub mod amf;
pub mod array;
pub mod byte_array;
pub mod date;
pub mod error;
pub mod json;
pub mod math;
pub mod number;
pub mod object;
pub mod regexp;
pub mod string;
pub mod utils;
pub mod vector;
pub mod xml;

use crate::natives::Pack;

pub fn packs() -> Vec<Pack> {
    vec![
        object::PACK,
        error::PACK,
        number::PACK,
        string::PACK,
        array::PACK,
        vector::PACK,
        math::PACK,
        date::PACK,
        regexp::PACK,
        json::PACK,
        xml::PACK,
        byte_array::PACK,
        utils::PACK,
    ]
}

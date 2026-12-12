//! ByteArray, and the interfaces it shares with sockets and streams.

use flint_heap::ObjRef;

use crate::builtins::amf;
use crate::bytes::{self, ByteArray};
use crate::natives::Pack;
use crate::object::{ClassId, NativeData};
use crate::strs::AvmStr;
use crate::value::{Value, to_i32};
use crate::{Cx, Res};

pub const PACK: Pack = Pack {
    decls: "
interface flash.utils::IDataInput
 g bytesAvailable:uint
 p endian:String objectEncoding:uint
 m readBoolean:Boolean readByte:int readBytes:void readDouble:Number readFloat:Number readInt:int
 m readMultiByte:String readObject:* readShort:int readUnsignedByte:uint readUnsignedInt:uint
 m readUnsignedShort:uint readUTF:String readUTFBytes:String
interface flash.utils::IDataOutput
 p endian:String objectEncoding:uint
 m writeBoolean:void writeByte:void writeBytes:void writeDouble:void writeFloat:void writeInt:void
 m writeMultiByte:void writeObject:void writeShort:void writeUnsignedInt:void writeUTF:void writeUTFBytes:void
interface flash.utils::IExternalizable
 m readExternal:void writeExternal:void
class flash.utils::ByteArray : IDataInput IDataOutput dynamic
 sv defaultObjectEncoding:uint=3
 g bytesAvailable:uint
 p length:uint position:uint endian:String objectEncoding:uint shareable:Boolean
 m readBoolean:Boolean readByte:int readBytes:void readDouble:Number readFloat:Number readInt:int
 m readMultiByte:String readObject:* readShort:int readUnsignedByte:uint readUnsignedInt:uint
 m readUnsignedShort:uint readUTF:String readUTFBytes:String
 m writeBoolean:void writeByte:void writeBytes:void writeDouble:void writeFloat:void writeInt:void
 m writeMultiByte:void writeObject:void writeShort:void writeUnsignedInt:void writeUTF:void writeUTFBytes:void
 m clear:void compress:void uncompress:void deflate:void inflate:void toString:String toJSON:*
class flash.utils::Endian final
 c BIG_ENDIAN:String=bigEndian LITTLE_ENDIAN:String=littleEndian
class flash.utils::CompressionAlgorithm final
 c ZLIB:String=zlib DEFLATE:String=deflate LZMA:String=lzma
class flash.net::ObjectEncoding final
 c AMF0:uint=0 AMF3:uint=3 DEFAULT:uint=3
 sv dynamicPropertyWriter:*
",
    fns: &[
        ("ByteArray.bytesAvailable", |cx, t, _| {
            let b = ba(cx, t)?;
            Ok(Value::Uint(b.data.len().saturating_sub(b.pos) as u32))
        }),
        ("ByteArray.length", |cx, t, _| Ok(Value::Uint(ba(cx, t)?.data.len() as u32))),
        ("ByteArray.length=", |cx, t, a| {
            let n = cx.uint(a, 0, 0)? as usize;
            if n > 1 << 29 {
                return Err(cx.error("MemoryError", 1000, "The system is out of memory."));
            }
            let b = ba(cx, t)?;
            b.data.resize(n, 0);
            b.pos = b.pos.min(n);
            Ok(Value::Undefined)
        }),
        ("ByteArray.position", |cx, t, _| Ok(Value::Uint(ba(cx, t)?.pos as u32))),
        ("ByteArray.position=", |cx, t, a| {
            let n = cx.uint(a, 0, 0)? as usize;
            ba(cx, t)?.pos = n;
            Ok(Value::Undefined)
        }),
        ("ByteArray.endian", |cx, t, _| {
            Ok(if ba(cx, t)?.little { "littleEndian" } else { "bigEndian" }.into())
        }),
        ("ByteArray.endian=", |cx, t, a| {
            let s = cx.string(a, 0, "")?;
            ba(cx, t)?.little = s.eq_str("littleEndian");
            Ok(Value::Undefined)
        }),
        ("ByteArray.objectEncoding", |cx, t, _| Ok(Value::Uint(ba(cx, t)?.encoding as u32))),
        ("ByteArray.objectEncoding=", |cx, t, a| {
            let n = cx.uint(a, 0, 3)?;
            ba(cx, t)?.encoding = if n == 0 { 0 } else { 3 };
            Ok(Value::Undefined)
        }),
        ("ByteArray.shareable", |_, _, _| Ok(Value::Bool(false))),
        ("ByteArray.readBoolean", |cx, t, _| Ok(Value::Bool(get::<1>(cx, t)?[0] != 0))),
        ("ByteArray.readByte", |cx, t, _| Ok(Value::Int(get::<1>(cx, t)?[0] as i8 as i32))),
        ("ByteArray.readUnsignedByte", |cx, t, _| Ok(Value::Uint(get::<1>(cx, t)?[0] as u32))),
        ("ByteArray.readShort", |cx, t, _| Ok(Value::Int(i16::from_be_bytes(get(cx, t)?) as i32))),
        ("ByteArray.readUnsignedShort", |cx, t, _| Ok(Value::Uint(u16::from_be_bytes(get(cx, t)?) as u32))),
        ("ByteArray.readInt", |cx, t, _| Ok(Value::Int(i32::from_be_bytes(get(cx, t)?)))),
        ("ByteArray.readUnsignedInt", |cx, t, _| Ok(Value::Uint(u32::from_be_bytes(get(cx, t)?)))),
        ("ByteArray.readFloat", |cx, t, _| Ok(Value::Number(f32::from_be_bytes(get(cx, t)?) as f64))),
        ("ByteArray.readDouble", |cx, t, _| Ok(Value::Number(f64::from_be_bytes(get(cx, t)?)))),
        ("ByteArray.readUTF", |cx, t, _| {
            let n = u16::from_be_bytes(get(cx, t)?) as usize;
            text(cx, t, n)
        }),
        ("ByteArray.readUTFBytes", |cx, t, a| {
            let n = cx.uint(a, 0, 0)? as usize;
            text(cx, t, n)
        }),
        ("ByteArray.readMultiByte", |cx, t, a| {
            let n = cx.uint(a, 0, 0)? as usize;
            let set = cx.string(a, 1, "")?.to_lower().to_string();
            if set.contains("utf-8") {
                return text(cx, t, n);
            }
            match ba(cx, t)?.read(n).map(|b| b.to_vec()) {
                Some(b) if set.contains("unicode") || set.contains("utf-16") => {
                    Ok(Value::Str(AvmStr::from_units(b.chunks_exact(2).map(|c| c[0] as u16 | (c[1] as u16) << 8).collect())))
                }
                Some(b) => Ok(Value::Str(AvmStr::latin(b))),
                None => Err(eof(cx)),
            }
        }),
        ("ByteArray.readBytes", read_bytes),
        ("ByteArray.readObject", read_object),
        ("ByteArray.writeBoolean", |cx, t, a| {
            let v = cx.boolean(a, 0, false) as u8;
            put(cx, t, [v])
        }),
        ("ByteArray.writeByte", |cx, t, a| {
            let v = cx.int(a, 0, 0)? as u8;
            put(cx, t, [v])
        }),
        ("ByteArray.writeShort", |cx, t, a| {
            let v = cx.int(a, 0, 0)? as u16;
            put(cx, t, v.to_be_bytes())
        }),
        ("ByteArray.writeInt", |cx, t, a| {
            let v = cx.int(a, 0, 0)?;
            put(cx, t, v.to_be_bytes())
        }),
        ("ByteArray.writeUnsignedInt", |cx, t, a| {
            let v = cx.uint(a, 0, 0)?;
            put(cx, t, v.to_be_bytes())
        }),
        ("ByteArray.writeFloat", |cx, t, a| {
            let v = cx.num(a, 0, 0.0)? as f32;
            put(cx, t, v.to_be_bytes())
        }),
        ("ByteArray.writeDouble", |cx, t, a| {
            let v = cx.num(a, 0, 0.0)?;
            put(cx, t, v.to_be_bytes())
        }),
        ("ByteArray.writeUTF", |cx, t, a| {
            let s = cx.string(a, 0, "")?.to_utf8().into_owned().into_bytes();
            if s.len() > 65535 {
                return Err(cx.range_error(2006, "The supplied index is out of bounds."));
            }
            let b = ba(cx, t)?;
            b.write_be((s.len() as u16).to_be_bytes());
            b.write(&s);
            Ok(Value::Undefined)
        }),
        ("ByteArray.writeUTFBytes", |cx, t, a| {
            let s = cx.string(a, 0, "")?.to_utf8().into_owned();
            ba(cx, t)?.write(s.as_bytes());
            Ok(Value::Undefined)
        }),
        ("ByteArray.writeMultiByte", |cx, t, a| {
            let s = cx.string(a, 0, "")?;
            let set = cx.string(a, 1, "")?.to_lower().to_string();
            let b: Vec<u8> = if set.contains("utf-8") {
                s.to_utf8().as_bytes().to_vec()
            } else {
                s.iter().map(|c| if c < 256 { c as u8 } else { b'?' }).collect()
            };
            ba(cx, t)?.write(&b);
            Ok(Value::Undefined)
        }),
        ("ByteArray.writeBytes", write_bytes),
        ("ByteArray.writeObject", |cx, t, a| {
            let v = a.first().cloned().unwrap_or_default();
            let amf3 = ba(cx, t)?.encoding == 3;
            let b = amf::encode(cx, &v, amf3)?;
            ba(cx, t)?.write(&b);
            Ok(Value::Undefined)
        }),
        ("ByteArray.clear", |cx, t, _| {
            let b = ba(cx, t)?;
            b.data = Vec::new();
            b.pos = 0;
            Ok(Value::Undefined)
        }),
        ("ByteArray.compress", |cx, t, a| {
            let k = cx.string(a, 0, "zlib")?.to_string();
            let b = ba(cx, t)?;
            b.data = match k.as_str() {
                "deflate" => bytes::deflate(&b.data, false),
                "lzma" => bytes::lzma(&b.data),
                _ => bytes::deflate(&b.data, true),
            };
            b.pos = b.data.len();
            Ok(Value::Undefined)
        }),
        ("ByteArray.deflate", |cx, t, _| {
            let b = ba(cx, t)?;
            b.data = bytes::deflate(&b.data, false);
            b.pos = b.data.len();
            Ok(Value::Undefined)
        }),
        ("ByteArray.uncompress", |cx, t, a| {
            let k = cx.string(a, 0, "zlib")?.to_string();
            unpack(cx, t, &k)
        }),
        ("ByteArray.inflate", |cx, t, _| unpack(cx, t, "deflate")),
        ("ByteArray.toString", |cx, t, _| {
            let d = &ba(cx, t)?.data;
            let d = d.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(d);
            Ok(Value::Str(AvmStr::from_utf8_lenient(d)))
        }),
        ("ByteArray.toJSON", |_, _, _| Ok("ByteArray".into())),
    ],
    allocs: &[("ByteArray", alloc)],
};

fn alloc(cx: &mut Cx, _: ClassId) -> Res<NativeData> {
    let _ = cx;
    Ok(NativeData::Bytes(Box::default()))
}

pub fn ba<'a>(cx: &'a mut Cx, t: &Value) -> Res<&'a mut ByteArray> {
    let o = match (crate::props::native(cx, t), t) {
        (Some(NativeData::Bytes(_)), Value::Obj(o)) => *o,
        _ if t.is_nullish() => return Err(cx.null_param("bytes")),
        _ => {
            return Err(
                cx.type_error(1034, "Type Coercion failed: cannot convert value to flash.utils.ByteArray.")
            );
        }
    };
    match &mut cx.avm.heap.get_mut(o).native {
        NativeData::Bytes(b) => Ok(b),
        _ => unreachable!(),
    }
}

/// A new ByteArray holding these bytes.
pub fn make(cx: &mut Cx, data: Vec<u8>) -> Value {
    let c = cx.avm.known.byte_array;
    Value::Obj(cx.avm.alloc(c, NativeData::Bytes(Box::new(ByteArray { data, ..ByteArray::default() }))))
}

pub fn data_of<'a>(cx: &'a Cx, o: ObjRef) -> Option<&'a Vec<u8>> {
    match &cx.avm.heap.get(o).native {
        NativeData::Bytes(b) => Some(&b.data),
        _ => None,
    }
}

pub fn eof(cx: &mut Cx) -> crate::Avm2Error {
    cx.error("EOFError", 2030, "End of file was encountered.")
}

fn get<const N: usize>(cx: &mut Cx, t: &Value) -> Res<[u8; N]> {
    match ba(cx, t)?.read_be::<N>() {
        Some(b) => Ok(b),
        None => Err(eof(cx)),
    }
}

fn put<const N: usize>(cx: &mut Cx, t: &Value, b: [u8; N]) -> Res<Value> {
    ba(cx, t)?.write_be(b);
    Ok(Value::Undefined)
}

fn text(cx: &mut Cx, t: &Value, n: usize) -> Res<Value> {
    match ba(cx, t)?.read(n) {
        Some(b) => {
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
            // Text stops at the first NUL.
            let b = b.split(|c| *c == 0).next().unwrap_or(b);
            Ok(Value::Str(AvmStr::from_utf8_lenient(b)))
        }
        None => Err(eof(cx)),
    }
}

fn unpack(cx: &mut Cx, t: &Value, k: &str) -> Res<Value> {
    let b = ba(cx, t)?;
    if b.data.is_empty() {
        return Ok(Value::Undefined);
    }
    let out = match k {
        "deflate" => bytes::inflate(&b.data, false),
        "lzma" => bytes::unlzma(&b.data),
        _ => bytes::inflate(&b.data, true),
    };
    match out {
        Some(d) => {
            b.data = d;
            b.pos = 0;
            Ok(Value::Undefined)
        }
        None => Err(cx.error("IOError", 2058, "There was an error decompressing the data.")),
    }
}

fn read_bytes(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let (off, n) = (cx.uint(a, 1, 0)? as usize, cx.uint(a, 2, 0)? as usize);
    let b = ba(cx, t)?;
    let n = if n == 0 { b.data.len().saturating_sub(b.pos) } else { n };
    let Some(d) = b.read(n).map(|d| d.to_vec()) else {
        return Err(eof(cx));
    };
    let o = ba(cx, a.first().unwrap_or(&Value::Null))?;
    if o.data.len() < off + n {
        o.data.resize(off + n, 0);
    }
    o.data[off..off + n].copy_from_slice(&d);
    Ok(Value::Undefined)
}

fn write_bytes(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let (off, n) = (cx.uint(a, 1, 0)? as usize, cx.uint(a, 2, 0)? as usize);
    let s = ba(cx, a.first().unwrap_or(&Value::Null))?;
    let off = off.min(s.data.len());
    let n = if n == 0 { s.data.len() - off } else { n };
    let Some(d) = s.data.get(off..off + n).map(|d| d.to_vec()) else {
        return Err(cx.range_error(2006, "The supplied index is out of bounds."));
    };
    ba(cx, t)?.write(&d);
    Ok(Value::Undefined)
}

fn read_object(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let b = ba(cx, t)?;
    let (data, pos, amf3) = (b.data.clone(), b.pos, b.encoding == 3);
    let mut r = amf::Reader::new(&data[pos.min(data.len())..]);
    match r.value(cx, amf3) {
        Some(v) => {
            let used = r.pos;
            ba(cx, t)?.pos = pos + used;
            Ok(v)
        }
        None => Err(eof(cx)),
    }
}

#[allow(unused)]
fn int(v: &Value) -> i32 {
    to_i32(v.prim_number())
}

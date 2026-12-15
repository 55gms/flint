//! SharedObject: getLocal, data, flush, clear and getSize, stored exactly
//! as Ruffle's web player stores them, so saves made under Ruffle load.
//!
//! - Key: Ruffle's `local_shared_object_key` (core/src/shared_object.rs):
//!   `<host>/<swf path>/<name>`, `localhost` for file URLs, `#` before
//!   names with a slash, and nothing for invalid names or `.`-segments.
//!   Ruffle master (2026-11-15) files network movies from localhost under
//!   `#localhost`; the Ruffle the site runs (0.8.0 and older) doesn't, and
//!   its keys are the ones saves exist under, so neither does Flint.
//! - Value: base64 (standard alphabet, padded) of the `.sol` bytes that
//!   flash-lso writes: the `00 BF` header, the body length, `TCSO`, the
//!   name (the key's last segment), AMF0, then each property of `data` as
//!   name, AMF0 value and a 0 byte. Arrays are always ECMA arrays; slot 0
//!   of the reference table is `data` itself; functions are left out.
//!
//! Written from those notes and flash-lso's format (both MIT/Apache-2.0);
//! no code was copied.

use std::collections::HashMap;

use flint_heap::ObjRef;

use crate::builtins::{arg, global};
use crate::object::{DONT_DELETE, DONT_ENUM, Kind, Native};
use crate::value::Value;
use crate::{Avm1, Avm1Host, Res};

/// Ruffle's storage key for `SharedObject.getLocal(name, local_path,
/// secure)` from a movie at `movie_url`, or None when it can't be made.
pub fn shared_object_key(movie_url: &str, name: &str, local_path: Option<&str>, secure: bool) -> Option<String> {
    const INVALID: &str = "~%&\\;:\"',<>?# ";
    if name.chars().any(|c| INVALID.contains(c)) {
        return None;
    }
    let url = Url::parse(movie_url)?;
    if secure && url.scheme != "https" {
        return None;
    }
    let mut path = url.path.as_str();
    path = path.strip_prefix('/').unwrap_or(path);
    path = path.strip_suffix('/').unwrap_or(path);
    let host = if url.scheme == "file" {
        let b = path.as_bytes();
        if b.len() >= 3 && b[1] == b':' && b[2] == b'/' {
            path = &path[3..];
        }
        "localhost"
    } else {
        url.host.as_str()
    };
    let local = match local_path {
        Some(lp) => {
            if lp.is_empty() {
                return None;
            }
            let lp = lp.strip_suffix('/').unwrap_or(lp);
            let lp = lp.strip_prefix('/').unwrap_or(lp);
            if path.starts_with(lp) && (lp.is_empty() || path.len() == lp.len() || path[lp.len()..].starts_with('/')) {
                lp
            } else {
                return None;
            }
        }
        None => path,
    };
    let prefix = if name.contains('/') { "#" } else { "" };
    let full = format!("{host}/{local}/{prefix}{name}");
    if full.split('/').any(|s| s.starts_with('.')) {
        return None;
    }
    Some(full)
}

/// The parts of an absolute URL the key needs (the page hands over
/// WHATWG-normalised hrefs, so no normalisation happens here).
struct Url {
    scheme: String,
    host: String,
    path: String,
}

impl Url {
    fn parse(s: &str) -> Option<Url> {
        let s = s.trim();
        let colon = s.find(':')?;
        let scheme = &s[..colon];
        let mut chars = scheme.chars();
        if !chars.next()?.is_ascii_alphabetic() || !chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            return None;
        }
        let scheme = scheme.to_ascii_lowercase();
        let rest = &s[colon + 1..];
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let (host, path) = if let Some(r) = rest.strip_prefix("//") {
            let end = r.find('/').unwrap_or(r.len());
            let auth = &r[..end];
            let auth = auth.rsplit('@').next().unwrap_or(auth);
            let host = if auth.starts_with('[') {
                auth.find(']').map(|i| &auth[..=i]).unwrap_or(auth)
            } else {
                auth.split(':').next().unwrap_or(auth)
            };
            let path = if end < r.len() { &r[end..] } else { "/" };
            (host.to_ascii_lowercase(), path.to_string())
        } else {
            (String::new(), rest.to_string())
        };
        Some(Url { scheme, host, path })
    }
}

// ---- base64 (standard alphabet, padded) ----

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

// ---- writing ----

const OBJECT_END: [u8; 3] = [0, 0, 9];
/// Deepest nesting written or read; deeper values become undefined.
const MAX_DEPTH: u32 = 256;

struct Writer {
    out: Vec<u8>,
    refs: HashMap<ObjRef, u16>,
    next: u16,
}

impl Writer {
    fn str(&mut self, s: &str) {
        let b = s.as_bytes();
        let n = b.len().min(u16::MAX as usize);
        self.out.extend((n as u16).to_be_bytes());
        self.out.extend(&b[..n]);
    }

    /// A new referenceable value: its slot, or a reference to the old one.
    fn reference(&mut self, o: ObjRef) -> bool {
        if let Some(r) = self.refs.get(&o) {
            self.out.push(7);
            self.out.extend(r.to_be_bytes());
            return true;
        }
        self.refs.insert(o, self.next);
        self.next = self.next.saturating_add(1);
        false
    }
}

/// An own property as serialisation sees it: getters are undefined.
struct Entry {
    name: String,
    value: Value,
}

fn own_entries(avm: &Avm1, o: ObjRef) -> Vec<Entry> {
    let obj = avm.heap.get(o);
    let mut out = Vec::new();
    if let Kind::Array(v) = &obj.kind {
        for (i, x) in v.iter().enumerate() {
            out.push(Entry { name: i.to_string(), value: x.clone() });
        }
    }
    for (k, i) in obj.props.entries(&avm.shapes) {
        let Some(p) = obj.props.slot(i) else {
            continue;
        };
        if p.flags & DONT_ENUM != 0 {
            continue;
        }
        let value = if p.accessor.is_some() { Value::Undefined } else { p.value.clone() };
        out.push(Entry { name: avm.atoms.str(k).to_string(), value });
    }
    out
}

/// The registered class name of `o` (Object.registerClass), for typed
/// objects.
fn class_name(avm: &mut Avm1, o: ObjRef) -> Option<String> {
    let ctor = match avm.get_own(o, "constructor") {
        Some(c) => c,
        None => {
            let a = avm.names.constructor_;
            let mut cur = Some(o);
            let mut found = Value::Undefined;
            for _ in 0..256 {
                let Some(c) = cur else { break };
                let ob = avm.heap.get(c);
                if let Some(p) = ob.props.get(&avm.shapes, &avm.atoms, a, false) {
                    found = p.value.clone();
                    break;
                }
                cur = ob.proto;
            }
            found
        }
    };
    let Value::Object(c) = ctor else {
        return None;
    };
    avm.registered.iter().find(|(_, v)| **v == c).map(|(k, _)| k.clone())
}

fn write_value(avm: &mut Avm1, w: &mut Writer, v: &Value, depth: u32) {
    match v {
        Value::Undefined => w.out.push(6),
        Value::Null => w.out.push(5),
        Value::Bool(b) => w.out.extend([1, *b as u8]),
        Value::Number(n) => {
            w.out.push(0);
            w.out.extend(n.to_be_bytes());
        }
        Value::String(s) => {
            if s.len() > 65535 {
                w.out.push(0x0C);
                w.out.extend((s.len() as u32).to_be_bytes());
                w.out.extend(s.as_bytes());
            } else {
                w.out.push(2);
                w.str(s);
            }
        }
        Value::Object(o) => {
            let o = *o;
            if depth > MAX_DEPTH {
                w.out.push(6);
                return;
            }
            let kind = match &avm.heap.get(o).kind {
                Kind::Clip(_) => 0,
                Kind::Array(_) => 1,
                Kind::Date(_) => 2,
                Kind::Native(n) if matches!(**n, Native::Xml(_)) => 3,
                _ => 4,
            };
            match kind {
                0 => w.out.push(6),
                1 => {
                    if w.reference(o) {
                        return;
                    }
                    let len = match &avm.heap.get(o).kind {
                        Kind::Array(v) => v.len() as u32,
                        _ => 0,
                    };
                    w.out.push(8);
                    w.out.extend(len.to_be_bytes());
                    write_props(avm, w, o, depth, true);
                    w.out.extend(OBJECT_END);
                }
                2 => {
                    if w.reference(o) {
                        return;
                    }
                    let t = match avm.heap.get(o).kind {
                        Kind::Date(t) => t,
                        _ => f64::NAN,
                    };
                    w.out.push(0x0B);
                    w.out.extend(t.to_be_bytes());
                    w.out.extend([0, 0]);
                }
                3 => {
                    let s = super::xml::node_to_string(avm, o);
                    w.out.push(0x0F);
                    w.out.extend((s.len() as u32).to_be_bytes());
                    w.out.extend(s.as_bytes());
                }
                _ => {
                    if w.reference(o) {
                        return;
                    }
                    match class_name(avm, o) {
                        Some(c) => {
                            w.out.push(0x10);
                            w.str(&c);
                        }
                        None => w.out.push(3),
                    }
                    write_props(avm, w, o, depth, false);
                    w.out.extend(OBJECT_END);
                }
            }
        }
    }
}

/// `o`'s properties as name/value pairs. Functions are left out of
/// objects; in arrays they become undefined.
fn write_props(avm: &mut Avm1, w: &mut Writer, o: ObjRef, depth: u32, array: bool) {
    for e in own_entries(avm, o) {
        let is_fn = avm.is_function(&e.value);
        if is_fn && !array {
            continue;
        }
        w.str(&e.name);
        if is_fn {
            w.out.push(6);
        } else {
            write_value(avm, w, &e.value, depth + 1);
        }
    }
}

/// The `.sol` bytes for `data` under the key `key`, or None when `data`
/// has nothing to write (Flash writes no empty files).
pub fn encode_sol(avm: &mut Avm1, key: &str, data: ObjRef) -> Option<Vec<u8>> {
    let mut w = Writer { out: Vec::new(), refs: HashMap::new(), next: 1 };
    w.refs.insert(data, 0);
    let mut count = 0;
    for e in own_entries(avm, data) {
        if avm.is_function(&e.value) {
            continue;
        }
        count += 1;
        w.str(&e.name);
        write_value(avm, &mut w, &e.value, 1);
        w.out.push(0);
    }
    if count == 0 {
        return None;
    }
    let name = key.rsplit('/').next().unwrap_or("<unknown>");
    let mut head = Vec::new();
    head.extend([0x54, 0x43, 0x53, 0x4F, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00]);
    head.extend((name.len().min(65535) as u16).to_be_bytes());
    head.extend(&name.as_bytes()[..name.len().min(65535)]);
    head.extend([0, 0, 0, 0]);
    let mut out = vec![0x00, 0xBF];
    out.extend(((head.len() + w.out.len()) as u32).to_be_bytes());
    out.extend(head);
    out.extend(w.out);
    Some(out)
}

// ---- reading ----

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
    refs: Vec<Value>,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.b.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(s)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_be_bytes([s[0], s[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn f64(&mut self) -> Option<f64> {
        self.take(8).map(|s| f64::from_be_bytes(s.try_into().unwrap_or([0; 8])))
    }

    fn str(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        self.take(n).map(|s| String::from_utf8_lossy(s).into_owned())
    }

    fn long_str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        self.take(n).map(|s| String::from_utf8_lossy(s).into_owned())
    }

    /// The object end marker (empty name, then 9) is next.
    fn at_end(&self) -> bool {
        self.b.get(self.pos..self.pos + 3) == Some(&OBJECT_END)
    }

    fn insert(&mut self, v: Value) {
        if self.refs.len() <= u16::MAX as usize {
            self.refs.push(v);
        }
    }
}

fn read_value(avm: &mut Avm1, r: &mut Reader, depth: u32) -> Option<Value> {
    if depth > MAX_DEPTH {
        return None;
    }
    Some(match r.u8()? {
        0 => Value::Number(r.f64()?),
        1 => Value::Bool(r.u8()? != 0),
        2 => Value::from(r.str()?),
        3 | 0x10 => {
            if r.b[r.pos - 1] == 0x10 {
                r.str()?;
            }
            let o = avm.new_object();
            r.insert(Value::Object(o));
            while !r.at_end() {
                let name = r.str()?;
                let v = read_value(avm, r, depth + 1)?;
                avm.define(o, &name, v, 0);
            }
            r.pos += 3;
            Value::Object(o)
        }
        5 => Value::Null,
        6 | 0x0D => Value::Undefined,
        7 => {
            let i = r.u16()? as usize;
            r.refs.get(i).cloned().unwrap_or(Value::Undefined)
        }
        8 => {
            let len = r.u32()?;
            let o = avm.new_array(Vec::new());
            r.insert(Value::Object(o));
            let mut items: Vec<Value> = Vec::new();
            let len = (len as usize).min(1 << 20);
            while !r.at_end() {
                let name = r.str()?;
                let v = read_value(avm, r, depth + 1)?;
                match crate::ops::parse_index(&name).filter(|i| *i < 1 << 20) {
                    Some(i) => {
                        if items.len() <= i {
                            items.resize(i + 1, Value::Undefined);
                        }
                        items[i] = v;
                    }
                    None => avm.define(o, &name, v, 0),
                }
            }
            r.pos += 3;
            if items.len() < len {
                items.resize(len, Value::Undefined);
            }
            avm.heap.get_mut(o).kind = Kind::Array(items);
            Value::Object(o)
        }
        0x0A => {
            let n = r.u32()? as usize;
            let o = avm.new_array(Vec::new());
            r.insert(Value::Object(o));
            let mut items = Vec::new();
            for _ in 0..n {
                items.push(read_value(avm, r, depth + 1)?);
            }
            avm.heap.get_mut(o).kind = Kind::Array(items);
            Value::Object(o)
        }
        0x0B => {
            let t = r.f64()?;
            r.u16()?;
            let p = avm.protos.date;
            let v = Value::Object(avm.alloc(Some(p), Kind::Date(t)));
            r.insert(v.clone());
            v
        }
        0x0C => Value::from(r.long_str()?),
        0x0F => {
            let s = r.long_str()?;
            super::xml::parse_document(avm, &s)
        }
        _ => return None,
    })
}

/// The `data` object stored in `.sol` bytes, or None if they don't parse.
pub fn decode_sol(avm: &mut Avm1, b: &[u8]) -> Option<ObjRef> {
    let mut r = Reader { b, pos: 0, refs: Vec::new() };
    if r.take(2)? != [0x00, 0xBF] {
        return None;
    }
    r.u32()?;
    if r.take(10)? != [0x54, 0x43, 0x53, 0x4F, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00] {
        return None;
    }
    r.str()?;
    r.take(3)?;
    if r.u8()? != 0 {
        // AMF3 files are written by AVM2 movies only.
        return None;
    }
    let data = avm.new_object();
    r.insert(Value::Object(data));
    while r.pos < b.len() {
        let name = r.str()?;
        let v = read_value(avm, &mut r, 1)?;
        r.u8()?;
        avm.define(data, &name, v, 0);
    }
    Some(data)
}

// ---- the class ----

fn key_of(avm: &Avm1, this: &Value) -> Option<String> {
    match avm.native(this) {
        Some(Native::SharedObject { key }) => Some(key.clone()),
        _ => None,
    }
}

fn data_of(avm: &mut Avm1, h: &mut dyn Avm1Host, this: &Value) -> Res<Option<ObjRef>> {
    let Value::Object(o) = this else {
        return Ok(None);
    };
    let d = avm.names.data;
    Ok(avm.get(h, *o, d)?.as_object())
}

fn get_local(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let name = avm.to_string(h, &arg(args, 0))?.to_string();
    let local_path = match args.get(1) {
        Some(Value::String(s)) => Some(s.to_string()),
        _ => None,
    };
    let secure = matches!(args.get(2), Some(Value::Bool(true)));
    let url = h.movie_url(0);
    let Some(key) = shared_object_key(&url, &name, local_path.as_deref(), secure) else {
        return Ok(Value::Null);
    };
    if let Some(o) = avm.shared_objects.get(&key) {
        return Ok(Value::Object(*o));
    }
    let p = avm.protos.shared_object;
    let so = avm.alloc(Some(p), Kind::Native(Box::new(Native::SharedObject { key: key.clone() })));
    let saved = h.storage_get(&key).and_then(|s| base64_decode(&s)).and_then(|b| decode_sol(avm, &b));
    let data = match saved {
        Some(d) => d,
        None => avm.new_object(),
    };
    let a = avm.names.data;
    avm.define_atom(so, a, Value::Object(data), DONT_DELETE);
    avm.shared_objects.insert(key, so);
    Ok(Value::Object(so))
}

/// Writes one SharedObject; false if storage refused it. Empty data removes
/// the save only when the game flushes it itself (`may_remove`): the flush on
/// page hide must not wipe a save that could not be read.
fn flush_one(avm: &mut Avm1, h: &mut dyn Avm1Host, so: ObjRef, may_remove: bool) -> Res<bool> {
    let this = Value::Object(so);
    let Some(key) = key_of(avm, &this) else {
        return Ok(false);
    };
    let Some(data) = data_of(avm, h, &this)? else {
        return Ok(true);
    };
    match encode_sol(avm, &key, data) {
        Some(bytes) => Ok(h.storage_set(&key, &base64_encode(&bytes))),
        None => {
            if may_remove {
                h.storage_remove(&key);
            }
            Ok(true)
        }
    }
}

fn flush(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Value::Object(o) = this else {
        return Ok(Value::Undefined);
    };
    if key_of(avm, &this).is_none() {
        return Ok(Value::Undefined);
    }
    Ok(Value::Bool(flush_one(avm, h, o, true)?))
}

fn clear(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    if let Some(data) = data_of(avm, h, &this)? {
        let names: Vec<String> = own_entries(avm, data).into_iter().map(|e| e.name).collect();
        for n in names {
            let a = avm.intern(&n);
            avm.delete(data, a);
        }
        if let Kind::Array(v) = &mut avm.heap.get_mut(data).kind {
            v.clear();
        }
    }
    if let Some(key) = key_of(avm, &this) {
        h.storage_remove(&key);
    }
    Ok(Value::Undefined)
}

fn get_size(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(key) = key_of(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let Some(data) = data_of(avm, h, &this)? else {
        return Ok(Value::Number(0.0));
    };
    Ok(Value::Number(encode_sol(avm, &key, data).map(|b| b.len()).unwrap_or(0) as f64))
}

fn construct(_: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    Ok(this)
}

impl Avm1 {
    /// Writes every SharedObject (page hide, unload).
    pub fn flush_shared_objects(&mut self, h: &mut dyn Avm1Host) {
        let mut all: Vec<(String, ObjRef)> = self.shared_objects.iter().map(|(k, v)| (k.clone(), *v)).collect();
        all.sort();
        for (_, so) in all {
            let _ = flush_one(self, h, so, false);
        }
    }
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.shared_object;
    let c = avm.new_class(construct, Some(construct), p);
    avm.define_fn(c, "getLocal", get_local);
    avm.define_fn(c, "getRemote", crate::builtins::ret_null);
    avm.define_fn(c, "deleteAll", crate::builtins::undef);
    avm.define_fn(c, "getDiskUsage", crate::builtins::undef);
    avm.define_fn(p, "flush", flush);
    avm.define_fn(p, "clear", clear);
    avm.define_fn(p, "getSize", get_size);
    for n in ["close", "connect", "send", "setFps"] {
        avm.define_fn(p, n, crate::builtins::undef);
    }
    global(avm, "SharedObject", Value::Object(c));
}

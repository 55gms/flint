//! Shell and loader hooks on `FlintPlayer`: JS-driven SWF streaming (so
//! `flint.js` never fetches the SWF twice), audio gesture state, FlashVars
//! parsing, link replacement maps and SharedObject key/encoding helpers.

use std::collections::HashMap;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::{FlintPlayer, dispatch, now, obj};

/// Extracts `{ k: v }` or `"a=1&b=2"` FlashVars from `options.params`.
pub(crate) fn read_params(val: Option<JsValue>) -> Vec<(String, String)> {
    let Some(v) = val else {
        return Vec::new();
    };
    if let Some(s) = v.as_string() {
        return s
            .split('&')
            .filter(|part| !part.is_empty())
            .map(|part| match part.split_once('=') {
                Some((k, v)) => (decode_uri_part(k), decode_uri_part(v)),
                None => (decode_uri_part(part), String::new()),
            })
            .collect();
    }
    if let Some(o) = v.dyn_ref::<js_sys::Object>() {
        let mut out = Vec::new();
        for entry in js_sys::Object::entries(o).iter() {
            let arr = js_sys::Array::from(&entry);
            if let Some(k) = arr.get(0).as_string() {
                let raw = arr.get(1);
                let val = if raw.is_null() || raw.is_undefined() {
                    String::new()
                } else {
                    js_sys::JsString::from(raw).into()
                };
                out.push((k, val));
            }
        }
        return out;
    }
    Vec::new()
}

fn decode_uri_part(s: &str) -> String {
    let plus = s.replace('+', " ");
    js_sys::decode_uri_component(&plus)
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or(plus)
}

/// Extracts `{ oldUrl: replacementUrl }` from `options.links`.
pub(crate) fn read_links(val: Option<JsValue>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(v) = val else {
        return out;
    };
    if let Some(o) = v.dyn_ref::<js_sys::Object>() {
        for entry in js_sys::Object::entries(o).iter() {
            let arr = js_sys::Array::from(&entry);
            if let (Some(k), Some(target)) = (arr.get(0).as_string(), arr.get(1).as_string()) {
                out.insert(k, target);
            }
        }
    }
    out
}

/// Handles `Request::Navigate`, applying `links` replacements first and
/// otherwise allowing only `http:` / `https:` in a new tab with noopener.
pub(crate) fn navigate(links: &HashMap<String, String>, url: &str) {
    let Some(w) = web_sys::window() else {
        return;
    };
    if let Some(target) = links.get(url) {
        if let Ok(Some(top)) = w.top() {
            if top.location().set_href(target).is_ok() {
                return;
            }
        }
        let _ = w.open_with_url_and_target(target, "_top");
        return;
    }
    let lower = url.trim_start().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let _ = w.open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer");
    }
}

#[wasm_bindgen]
impl FlintPlayer {
    /// Starts a JS-driven SWF stream (`push_bytes` … `finish_load`), so
    /// `flint.js` can hand over bytes already read during engine selection.
    pub fn begin_load(&self, url: String) {
        let mut i = self.inner.borrow_mut();
        i.load_start = now();
        let abs = web_sys::window()
            .and_then(|w| w.location().href().ok())
            .and_then(|base| web_sys::Url::new_with_base(&url, &base).ok())
            .map(|u| u.href())
            .unwrap_or(url);
        i.player.set_url(&abs);
    }

    /// Feeds the next chunk of SWF bytes into a JS-driven stream.
    pub fn push_bytes(&self, bytes: &[u8]) -> Result<(), JsValue> {
        let mut i = self.inner.borrow_mut();
        if i.destroyed {
            return Err(JsValue::from_str("destroyed"));
        }
        i.player.push_bytes(bytes).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Completes a JS-driven SWF stream and dispatches `flint:loaded` or `flint:error`.
    pub fn finish_load(&self) -> Result<(), JsValue> {
        let (res, canvas) = {
            let mut i = self.inner.borrow_mut();
            if i.destroyed {
                return Ok(());
            }
            let r = i.player.finish_bytes().map_err(|e| e.to_string());
            (r, i.canvas.clone())
        };
        match res {
            Ok(()) => {
                dispatch(&canvas, "flint:loaded", JsValue::NULL);
                Ok(())
            }
            Err(m) => {
                dispatch(&canvas, "flint:error", obj(&[("kind", "unsupported-swf".into()), ("message", m.clone().into())]));
                Err(JsValue::from_str(&m))
            }
        }
    }

    /// True when the game has started audio while WebAudio is suspended.
    pub fn audio_needs_gesture(&self) -> bool {
        self.inner
            .borrow()
            .audio
            .as_ref()
            .is_some_and(|a| a.needs_gesture())
    }

    /// Resumes the AudioContext from a user click/keypress.
    pub fn resume_audio(&self) {
        if let Some(a) = &self.inner.borrow().audio {
            a.resume();
        }
    }

    /// Current mute state.
    pub fn muted(&self) -> bool {
        self.inner.borrow().audio.as_ref().is_some_and(|a| a.is_muted())
    }

    /// Current quality (0 low, 1 medium, 2 high).
    pub fn quality(&self) -> u8 {
        self.inner.borrow().quality
    }

    /// Computes Flint's (Ruffle-compatible) localStorage key for a SharedObject.
    pub fn shared_object_key(movie_url: String, name: String, path: Option<String>) -> Option<String> {
        flint_core::storage::shared_object_key(&movie_url, &name, path.as_deref())
    }

    /// Encodes a JSON object string into base64 `.sol` bytes (AMF0 when
    /// `amf3` is false, AMF3 when true) for WAFlash save import.
    pub fn encode_shared_object(name: String, path: Option<String>, json: String) -> Result<String, JsValue> {
        let _ = path;
        let val = js_sys::JSON::parse(&json).map_err(|e| JsValue::from_str(&format!("invalid JSON: {e:?}")))?;
        let sol = encode_sol_from_js(&name, &val, true)?;
        Ok(flint_core::storage::base64_encode(&sol))
    }

    /// Encodes a JSON object string into base64 `.sol` bytes with explicit AMF version (0 or 3).
    pub fn encode_shared_object_version(name: String, amf3: bool, json: String) -> Result<String, JsValue> {
        let val = js_sys::JSON::parse(&json).map_err(|e| JsValue::from_str(&format!("invalid JSON: {e:?}")))?;
        let sol = encode_sol_from_js(&name, &val, amf3)?;
        Ok(flint_core::storage::base64_encode(&sol))
    }
}

// ---- JS value -> TCSO (.sol) AMF0/AMF3 encoder for WAFlash save import ----

fn write_utf16_be(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    let len = b.len().min(65535);
    out.extend((len as u16).to_be_bytes());
    out.extend(&b[..len]);
}

fn write_u29(out: &mut Vec<u8>, v: u32) {
    let v = v & 0x1FFF_FFFF;
    if v < 0x80 {
        out.push(v as u8);
    } else if v < 0x4000 {
        out.push(((v >> 7) as u8 & 0x7F) | 0x80);
        out.push(v as u8 & 0x7F);
    } else if v < 0x20_0000 {
        out.push(((v >> 14) as u8 & 0x7F) | 0x80);
        out.push(((v >> 7) as u8 & 0x7F) | 0x80);
        out.push(v as u8 & 0x7F);
    } else {
        out.push(((v >> 22) as u8 & 0x7F) | 0x80);
        out.push(((v >> 15) as u8 & 0x7F) | 0x80);
        out.push(((v >> 8) as u8 & 0x7F) | 0x80);
        out.push(v as u8);
    }
}

struct Amf3Out {
    buf: Vec<u8>,
    strings: HashMap<String, u32>,
}

impl Amf3Out {
    fn new() -> Self {
        Self { buf: Vec::new(), strings: HashMap::new() }
    }

    fn str3(&mut self, s: &str) {
        if s.is_empty() {
            self.buf.push(0x01);
            return;
        }
        if let Some(&idx) = self.strings.get(s) {
            write_u29(&mut self.buf, idx << 1);
            return;
        }
        let idx = self.strings.len() as u32;
        self.strings.insert(s.to_string(), idx);
        let b = s.as_bytes();
        write_u29(&mut self.buf, ((b.len() as u32) << 1) | 1);
        self.buf.extend(b);
    }

    fn val(&mut self, v: &JsValue) {
        if v.is_undefined() {
            self.buf.push(0x00);
        } else if v.is_null() {
            self.buf.push(0x01);
        } else if let Some(b) = v.as_bool() {
            self.buf.push(if b { 0x03 } else { 0x02 });
        } else if let Some(n) = v.as_f64() {
            let i = n as i32;
            if n.is_finite() && (i as f64) == n && (n != 0.0 || !n.is_sign_negative()) && (-0x1000_0000..0x1000_0000).contains(&i) {
                self.buf.push(0x04);
                write_u29(&mut self.buf, (i as u32) & 0x1FFF_FFFF);
            } else {
                self.buf.push(0x05);
                self.buf.extend(n.to_be_bytes());
            }
        } else if let Some(s) = v.as_string() {
            self.buf.push(0x06);
            self.str3(&s);
        } else if js_sys::Array::is_array(v) {
            let arr = js_sys::Array::from(v);
            self.buf.push(0x09);
            write_u29(&mut self.buf, (arr.length() << 1) | 1);
            self.str3(""); // end of associative part
            for item in arr.iter() {
                self.val(&item);
            }
        } else if let Some(o) = v.dyn_ref::<js_sys::Object>() {
            self.buf.push(0x0A);
            // Dynamic anonymous object traits: U29O-traits = 0b1011 (11)
            write_u29(&mut self.buf, 0x0B);
            self.str3(""); // anonymous class name
            for entry in js_sys::Object::entries(o).iter() {
                let pair = js_sys::Array::from(&entry);
                if let Some(k) = pair.get(0).as_string() {
                    if !k.is_empty() {
                        self.str3(&k);
                        self.val(&pair.get(1));
                    }
                }
            }
            self.str3("");
        } else {
            self.buf.push(0x01);
        }
    }
}

fn write_amf0(out: &mut Vec<u8>, v: &JsValue) {
    if v.is_undefined() {
        out.push(0x06);
    } else if v.is_null() {
        out.push(0x05);
    } else if let Some(b) = v.as_bool() {
        out.push(0x01);
        out.push(b as u8);
    } else if let Some(n) = v.as_f64() {
        out.push(0x00);
        out.extend(n.to_be_bytes());
    } else if let Some(s) = v.as_string() {
        let b = s.as_bytes();
        if b.len() <= 65535 {
            out.push(0x02);
            write_utf16_be(out, &s);
        } else {
            out.push(0x0C);
            out.extend((b.len() as u32).to_be_bytes());
            out.extend(b);
        }
    } else if js_sys::Array::is_array(v) {
        let arr = js_sys::Array::from(v);
        out.push(0x0A);
        out.extend(arr.length().to_be_bytes());
        for item in arr.iter() {
            write_amf0(out, &item);
        }
    } else if let Some(o) = v.dyn_ref::<js_sys::Object>() {
        out.push(0x03);
        for entry in js_sys::Object::entries(o).iter() {
            let pair = js_sys::Array::from(&entry);
            if let Some(k) = pair.get(0).as_string() {
                write_utf16_be(out, &k);
                write_amf0(out, &pair.get(1));
            }
        }
        out.extend([0, 0, 0x09]);
    } else {
        out.push(0x05);
    }
}

fn encode_sol_from_js(name: &str, root: &JsValue, amf3: bool) -> Result<Vec<u8>, JsValue> {
    let Some(obj) = root.dyn_ref::<js_sys::Object>() else {
        return Err(JsValue::from_str("SharedObject data must be a JSON object"));
    };
    let short = name.rsplit('/').next().unwrap_or(name);
    let mut out = Vec::new();
    out.extend(b"\0\xbf\0\0\0\0TCSO\0\x04\0\0\0\0");
    write_utf16_be(&mut out, short);
    out.extend((if amf3 { 3u32 } else { 0u32 }).to_be_bytes());
    if amf3 {
        let mut w = Amf3Out::new();
        for entry in js_sys::Object::entries(obj).iter() {
            let pair = js_sys::Array::from(&entry);
            if let Some(k) = pair.get(0).as_string() {
                w.str3(&k);
                w.val(&pair.get(1));
                w.buf.push(0);
            }
        }
        out.extend(w.buf);
    } else {
        for entry in js_sys::Object::entries(obj).iter() {
            let pair = js_sys::Array::from(&entry);
            if let Some(k) = pair.get(0).as_string() {
                write_utf16_be(&mut out, &k);
                write_amf0(&mut out, &pair.get(1));
                out.push(0);
            }
        }
    }
    let len = (out.len() - 6) as u32;
    out[2..6].copy_from_slice(&len.to_be_bytes());
    Ok(out)
}

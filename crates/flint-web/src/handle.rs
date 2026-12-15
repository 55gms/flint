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
}

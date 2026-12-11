//! Streaming fetch: hands each chunk of the response body over as it
//! arrives, so parsing and the first frame start before the download ends.

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

fn err(v: JsValue) -> String {
    v.as_string()
        .or_else(|| js_sys::Reflect::get(&v, &"message".into()).ok().and_then(|m| m.as_string()))
        .unwrap_or_else(|| format!("{v:?}"))
}

/// Fetches `url` and calls `chunk` with each piece of the body. Stops at the
/// first error `chunk` returns.
pub async fn stream(url: &str, mut chunk: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let window = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(url)).await.map_err(err)?.unchecked_into();
    if !resp.ok() {
        return Err(format!("HTTP {} for {url}", resp.status()));
    }
    let body = resp.body().ok_or("response has no body")?;
    let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    loop {
        let r = JsFuture::from(reader.read()).await.map_err(err)?;
        let done = js_sys::Reflect::get(&r, &"done".into()).map_err(err)?.as_bool().unwrap_or(true);
        if done {
            return Ok(());
        }
        let value = js_sys::Reflect::get(&r, &"value".into()).map_err(err)?;
        let bytes = js_sys::Uint8Array::new(&value).to_vec();
        chunk(&bytes)?;
    }
}

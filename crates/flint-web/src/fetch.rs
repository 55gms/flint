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
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(err)?
        .unchecked_into();
    read_body(resp, url, |bytes, _| chunk(bytes)).await
}

async fn read_body(
    resp: web_sys::Response,
    url: &str,
    mut chunk: impl FnMut(&[u8], Option<u32>) -> Result<(), String>,
) -> Result<(), String> {
    // Content-Length describes encoded bytes when HTTP compression is in use.
    let headers = resp.headers();
    let total = if headers.has("content-encoding").unwrap_or(true) {
        None
    } else {
        headers.get("content-length").ok().flatten().and_then(|s| s.parse().ok())
    };
    if !resp.ok() {
        return Err(format!("HTTP {} for {url}", resp.status()));
    }
    let body = resp.body().ok_or("response has no body")?;
    let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    loop {
        let r = JsFuture::from(reader.read()).await.map_err(err)?;
        let done = js_sys::Reflect::get(&r, &"done".into())
            .map_err(err)?
            .as_bool()
            .unwrap_or(true);
        if done {
            return Ok(());
        }
        let value = js_sys::Reflect::get(&r, &"value".into()).map_err(err)?;
        let bytes = js_sys::Uint8Array::new(&value).to_vec();
        if let Err(e) = chunk(&bytes, total) {
            let _ = reader.cancel();
            return Err(e);
        }
    }
}

/// On an https page, browsers block http requests: ask over https instead.
pub fn for_page(url: String) -> String {
    let secure = web_sys::window()
        .and_then(|w| w.location().protocol().ok())
        .is_some_and(|p| p == "https:");
    match url.strip_prefix("http://") {
        Some(rest) if secure => format!("https://{rest}"),
        _ => url,
    }
}

/// Fetches a GET or a POST with a form-encoded body. A movie asks without the
/// site's cookies: a movie from anywhere must not act as the signed-in player.
async fn request(url: &str, method: &str, body: Option<&str>) -> Result<web_sys::Response, String> {
    let window = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    init.set_credentials(web_sys::RequestCredentials::Omit);
    if let Some(b) = body {
        init.set_body(&JsValue::from_str(b));
        let headers = web_sys::Headers::new().map_err(err)?;
        headers
            .set("Content-Type", "application/x-www-form-urlencoded")
            .map_err(err)?;
        init.set_headers(&headers);
    }
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(url, &init))
        .await
        .map_err(err)?
        .unchecked_into();
    if !resp.ok() {
        return Err(format!("HTTP {} for {url}", resp.status()));
    }
    Ok(resp)
}

#[cfg(feature = "avm2")]
pub async fn movie(
    url: &str,
    method: &str,
    body: Option<&str>,
    chunk: impl FnMut(&[u8], Option<u32>) -> Result<(), String>,
) -> Result<(), String> {
    let resp = request(url, method, body).await?;
    read_body(resp, url, chunk).await
}

pub async fn fetch_all(url: &str, method: &str, body: Option<&str>) -> Result<Vec<u8>, String> {
    let resp = request(url, method, body).await?;
    let buf = JsFuture::from(resp.array_buffer().map_err(err)?).await.map_err(err)?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

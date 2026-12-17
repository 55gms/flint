//! Flint in the browser: `FlintPlayer` owns a canvas, a WebGL2 backend and
//! a `requestAnimationFrame` loop, and streams the SWF in with fetch.
//!
//! Events on the canvas: `flint:firstframe` (`detail.ms`, from `load` to the
//! first frame drawn), `flint:loaded`, `flint:error` (`detail.message`).

mod audio;
mod fetch;
mod handle;
mod images;
mod input;
mod storage;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use flint_core::render::Viewport;
use flint_core::{BENCH_SEED, Player, PlayerConfig, Quality, Request};
use flint_render::GlBackend;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

struct Inner {
    player: Player,
    canvas: web_sys::HtmlCanvasElement,
    playing: bool,
    destroyed: bool,
    last_ts: Option<f64>,
    load_start: f64,
    first_frame_ms: Option<f64>,
    first_frame_ts: Option<f64>,
    raf_id: Option<i32>,
    raf: Option<Closure<dyn FnMut(f64)>>,
    size: (u32, u32),
    dpr: f32,
    /// A contact sheet is shown: the movie no longer runs or draws.
    sheet: bool,
    /// flint:firstframe is dispatched once no borrow is held.
    first_frame_pending: bool,
    /// DOM listeners, removed on destroy.
    listeners: Vec<input::Listener>,
    cursor: &'static str,
    /// Where device fonts are fetched from (`fonts/<name>.ttf`).
    font_base: String,
    /// The WebAudio context, resumed on the first user gesture.
    audio: Option<audio::AudioControl>,
    /// The hidden text area used while an input text field has focus.
    textarea: Option<web_sys::HtmlTextAreaElement>,
    /// URL replacement map (`oldUrl -> replacementUrl`).
    links: HashMap<String, String>,
    /// Current quality setting (0 low, 1 medium, 2 high).
    quality: u8,
    /// Last reported audio-blocked state (for `flint:audioblocked` / `flint:audioresumed`).
    audio_blocked: bool,
}

fn now() -> f64 {
    web_sys::window().and_then(|w| w.performance()).map(|p| p.now()).unwrap_or(0.0)
}

pub(crate) fn dispatch(canvas: &web_sys::HtmlCanvasElement, name: &str, detail: JsValue) {
    let init = web_sys::CustomEventInit::new();
    init.set_bubbles(true);
    init.set_detail(&detail);
    if let Ok(ev) = web_sys::CustomEvent::new_with_event_init_dict(name, &init) {
        let _ = canvas.dispatch_event(&ev);
    }
}

pub(crate) fn obj(pairs: &[(&str, JsValue)]) -> JsValue {
    let o = js_sys::Object::new();
    for (k, v) in pairs {
        let _ = js_sys::Reflect::set(&o, &(*k).into(), v);
    }
    o.into()
}

impl Inner {
    /// Keeps the backing store at the canvas's CSS size times the device
    /// pixel ratio.
    fn fit(&mut self) {
        let dpr = web_sys::window().map(|w| w.device_pixel_ratio()).unwrap_or(1.0).max(0.25) as f32;
        let css_w = self.canvas.client_width().max(1) as f32;
        let css_h = self.canvas.client_height().max(1) as f32;
        let w = (css_w * dpr).round().max(1.0) as u32;
        let h = (css_h * dpr).round().max(1.0) as u32;
        if (w, h) != self.size || dpr != self.dpr {
            self.size = (w, h);
            self.dpr = dpr;
            self.canvas.set_width(w);
            self.canvas.set_height(h);
            self.player.resize(w, h);
        }
    }

    fn viewport(&self) -> Viewport {
        Viewport { width_px: self.size.0, height_px: self.size.1, dpr: self.dpr }
    }

    /// Requests the movie made: page navigation, fscommand, errors, traces.
    /// Returned so events dispatch with no borrow held.
    fn requests(&mut self) -> Vec<Request> {
        let cur = self.player.cursor();
        if cur != self.cursor {
            self.cursor = cur;
            let _ = self.canvas.style().set_property("cursor", cur);
        }
        self.player.take_requests()
    }

    fn draw_now(&mut self, ts: f64) {
        let vp = Viewport { width_px: self.size.0, height_px: self.size.1, dpr: self.dpr };
        self.player.render(vp);
        self.player.submit();
        if self.first_frame_ms.is_none() && self.player.started() {
            let ms = now() - self.load_start;
            self.first_frame_ms = Some(ms);
            self.first_frame_ts = Some(ts);
            self.first_frame_pending = true;
        }
    }

    fn draw(&mut self) {
        self.fit();
        self.draw_now(self.last_ts.unwrap_or_else(now));
    }

    fn frame(&mut self, ts: f64) {
        if self.sheet {
            return;
        }
        let dt = self.last_ts.map(|l| ts - l).unwrap_or(0.0);
        self.last_ts = Some(ts);
        self.player.tick(if self.playing { dt } else { 0.0 });
        self.fit();
        let warmup = self.first_frame_ts.is_none_or(|t| ts - t < 120.0);
        if self.first_frame_ms.is_none() || (!self.player.images_pending() && (warmup || self.player.needs_draw())) {
            self.draw_now(ts);
        } else if !self.player.images_pending() {
            self.player.idle();
        }
    }
}

#[wasm_bindgen]
pub struct FlintPlayer {
    inner: Rc<RefCell<Inner>>,
}

fn wall() -> f64 {
    now()
}

fn random() -> f64 {
    js_sys::Math::random()
}

/// Carries out what the movie asked for.
pub(crate) fn handle_requests(inner: &Rc<RefCell<Inner>>, canvas: &web_sys::HtmlCanvasElement, reqs: Vec<Request>) {
    for r in reqs {
        match r {
            Request::LoadFont { face, file } => {
                let base = inner.borrow().font_base.clone();
                let url = format!("{base}{file}.ttf");
                let weak = Rc::downgrade(inner);
                wasm_bindgen_futures::spawn_local(async move {
                    let mut bytes = Vec::new();
                    let r = fetch::stream(&url, |chunk| {
                        bytes.extend_from_slice(chunk);
                        Ok(())
                    })
                    .await;
                    match r {
                        Ok(()) => {
                            if let Some(inner) = weak.upgrade() {
                                if let Ok(mut i) = inner.try_borrow_mut() {
                                    i.player.add_device_font(face, &bytes);
                                }
                            }
                        }
                        Err(e) => web_sys::console::warn_1(&format!("flint: device font {url}: {e}").into()),
                    }
                });
            }
            Request::Navigate { url, .. } => {
                let links = inner.borrow().links.clone();
                handle::navigate(&links, &url);
            }
            Request::FsCommand { command, args } => {
                dispatch(canvas, "flint:fscommand", obj(&[("command", command.into()), ("args", args.into())]));
            }
            Request::Error { kind, message } => {
                dispatch(canvas, "flint:error", obj(&[("kind", kind.into()), ("message", message.into())]));
            }
            Request::Trace(m) => web_sys::console::log_1(&format!("trace: {m}").into()),
            Request::Load { id, url, method, body } => {
                // Relative to the movie's URL; any origin (no policy files).
                let base = inner.borrow().player.url().to_string();
                #[cfg(feature = "avm2")]
                let base = inner.borrow().player.request_movie_url(id)
                    .and_then(|movie| web_sys::Url::new_with_base(movie, &base).ok())
                    .map(|u| u.href()).unwrap_or(base);
                let abs = web_sys::Url::new_with_base(&url, &base).map(|u| u.href()).unwrap_or(url);
                let abs = fetch::for_page(abs);
                let weak = Rc::downgrade(inner);
                wasm_bindgen_futures::spawn_local(async move {
                    let request = fetch::fetch_all(&abs, &method, body.as_deref());
                    #[cfg(feature = "avm2")]
                    let r = if weak.upgrade().is_some_and(|i| i.borrow().player.loading_movie(id)) {
                        fetch::movie(&abs, &method, body.as_deref(), |bytes, total| {
                            let i = weak.upgrade().ok_or("destroyed")?;
                            let mut i = i.borrow_mut();
                            if i.destroyed || !i.player.push_movie_bytes(id, bytes, total) {
                                return Err("movie load cancelled".into());
                            }
                            Ok(())
                        })
                        .await
                        .map(|_| Vec::new())
                    } else {
                        request.await
                    };
                    #[cfg(not(feature = "avm2"))]
                    let r = request.await;
                    if let Err(e) = &r {
                        web_sys::console::warn_1(&format!("flint: load {abs}: {e}").into());
                    }
                    if let Some(i) = weak.upgrade() {
                        if let Ok(mut i) = i.try_borrow_mut() {
                            i.player.load_done(id, r);
                        }
                    }
                });
            }
        }
    }
}

fn schedule(inner: &Rc<RefCell<Inner>>) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let mut i = inner.borrow_mut();
    if i.destroyed {
        return;
    }
    if let Some(cb) = i.raf.as_ref() {
        i.raf_id = window.request_animation_frame(cb.as_ref().unchecked_ref()).ok();
    }
}

#[wasm_bindgen]
impl FlintPlayer {
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: web_sys::HtmlCanvasElement, options: Option<js_sys::Object>) -> Result<FlintPlayer, JsValue> {
        let opt = |k: &str| options.as_ref().and_then(|o| js_sys::Reflect::get(o, &k.into()).ok()).filter(|v| !v.is_undefined());
        let bench = opt("bench").map(|v| v.is_truthy()).unwrap_or(false);
        // `pageClock`: bench mode on the page's (driven) clock.
        let page_clock = opt("pageClock").map(|v| v.is_truthy()).unwrap_or(false);
        let fixed = bench && !page_clock;
        // Device fonts: the `fontBase` option, else /assets/fonts/ on this
        // origin.
        let mut font_base = opt("fontBase").and_then(|v| v.as_string()).unwrap_or_else(|| "/assets/fonts/".to_string());
        if !font_base.ends_with('/') {
            font_base.push('/');
        }
        std::panic::set_hook(Box::new(|info| web_sys::console::error_1(&format!("flint: {info}").into())));
        let opts = obj(&[
            ("antialias", false.into()),
            ("alpha", false.into()),
            ("depth", false.into()),
            ("stencil", false.into()),
            ("premultipliedAlpha", true.into()),
            ("preserveDrawingBuffer", false.into()),
        ]);
        let ctx: web_sys::WebGl2RenderingContext = canvas
            .get_context_with_context_options("webgl2", &opts)?
            .ok_or_else(|| JsValue::from_str("WebGL2 is not available"))?
            .unchecked_into();
        let gl = glow::Context::from_webgl2_context(ctx);
        let date = js_sys::Date::new_0();
        let mut player = Player::new(PlayerConfig {
            image_decoder: Box::new(images::WebImageDecoder::default()),
            quality: Quality::High,
            bench,
            // Bench runs start every clock at the same date.
            bench_page_clock: page_clock,
            plain: opt("plain").map(|v| v.is_truthy()).unwrap_or(false),
            epoch_ms: if fixed { BENCH_SEED as f64 } else { date.get_time() },
            tz_offset_min: if fixed { 0.0 } else { -date.get_timezone_offset() },
            url: String::new(),
            movie_url: opt("movieUrl").and_then(|v| v.as_string()).unwrap_or_default(),
            storage: Box::new(storage::WebStorage::new()),
            wall_clock: Some(wall),
            random: Some(random),
            fonts: true,
            params: handle::read_params(opt("params")),
        });
        let links = handle::read_links(opt("links"));
        player.attach_backend(Box::new(GlBackend::new(gl)));
        let audio = match audio::WebAudio::new() {
            Some((backend, control)) => {
                player.attach_audio(Box::new(backend));
                Some(control)
            }
            None => None,
        };
        let inner = Rc::new(RefCell::new(Inner {
            player,
            canvas,
            playing: true,
            destroyed: false,
            last_ts: None,
            load_start: now(),
            first_frame_ms: None,
            first_frame_ts: None,
            raf_id: None,
            raf: None,
            size: (0, 0),
            dpr: 1.0,
            sheet: false,
            first_frame_pending: false,
            listeners: Vec::new(),
            cursor: "default",
            font_base,
            audio,
            textarea: None,
            links,
            quality: 2,
            audio_blocked: false,
        }));
        input::attach(&inner);
        let flush = storage::attach_flush(&inner);
        inner.borrow_mut().listeners.extend(flush);
        let weak = Rc::downgrade(&inner);
        let cb = Closure::<dyn FnMut(f64)>::new(move |ts: f64| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if inner.borrow().destroyed {
                return;
            }
            let (first, audio_change, reqs, canvas) = {
                let mut i = inner.borrow_mut();
                i.frame(ts);
                let first = if std::mem::take(&mut i.first_frame_pending) { i.first_frame_ms } else { None };
                let blocked = i.audio.as_ref().is_some_and(|a| a.needs_gesture());
                let audio_change = if blocked != i.audio_blocked {
                    i.audio_blocked = blocked;
                    Some(blocked)
                } else {
                    None
                };
                (first, audio_change, i.requests(), i.canvas.clone())
            };
            if let Some(ms) = first {
                dispatch(&canvas, "flint:firstframe", obj(&[("ms", ms.into())]));
            }
            if let Some(blocked) = audio_change {
                dispatch(&canvas, if blocked { "flint:audioblocked" } else { "flint:audioresumed" }, JsValue::NULL);
            }
            handle_requests(&inner, &canvas, reqs);
            input::sync_text_focus(&Rc::downgrade(&inner));
            schedule(&inner);
        });
        inner.borrow_mut().raf = Some(cb);
        schedule(&inner);
        Ok(FlintPlayer { inner })
    }

    /// Streams the SWF at `url` into the player.
    pub fn load(&self, url: String) {
        {
            let mut i = self.inner.borrow_mut();
            i.load_start = now();
            let abs = web_sys::window()
                .and_then(|w| w.location().href().ok())
                .and_then(|base| web_sys::Url::new_with_base(&url, &base).ok())
                .map(|u| u.href())
                .unwrap_or_else(|| url.clone());
            i.player.set_url(&abs);
        }
        let inner = self.inner.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let r = fetch::stream(&url, |chunk| {
                let mut i = inner.borrow_mut();
                if i.destroyed {
                    return Err("destroyed".into());
                }
                i.player.push_bytes(chunk).map_err(|e| e.to_string())
            })
            .await;
            let r = r.and_then(|_| inner.borrow_mut().player.finish_bytes().map_err(|e| e.to_string()));
            // Listeners may call back into the player: no borrow held.
            let canvas = {
                let i = inner.borrow();
                if i.destroyed {
                    return;
                }
                i.canvas.clone()
            };
            match r {
                Ok(()) => dispatch(&canvas, "flint:loaded", JsValue::NULL),
                Err(m) => dispatch(&canvas, "flint:error", obj(&[("message", m.into())])),
            }
        });
    }

    pub fn play(&self) {
        let mut i = self.inner.borrow_mut();
        i.playing = true;
        if let Some(a) = &i.audio {
            a.resume();
        }
    }

    pub fn pause(&self) {
        let mut i = self.inner.borrow_mut();
        i.playing = false;
        if let Some(a) = &i.audio {
            a.suspend();
        }
    }

    /// Mutes or unmutes the movie's sound.
    pub fn set_muted(&self, muted: bool) {
        if let Some(b) = self.inner.borrow_mut().player.audio_backend_mut() {
            b.set_muted(muted);
        }
    }

    /// Advances one frame and draws it.
    pub fn step(&self) {
        let mut i = self.inner.borrow_mut();
        i.player.step();
        i.draw();
    }

    /// 0 low (no anti-aliasing), 1 medium, 2 high (4x MSAA for both).
    pub fn set_quality(&self, q: u8) {
        let mut i = self.inner.borrow_mut();
        i.quality = q.min(2);
        i.player.set_quality(Quality::from_u8(q));
    }

    /// Enable timing for the next interval, returning the top methods
    /// from the preceding one. No clock reads when disabled.
    #[cfg(all(feature = "avm2", any(debug_assertions, feature = "profiler")))]
    pub fn profile(&self, enable: bool) -> JsValue {
        let mut i = self.inner.borrow_mut();
        let Some(vm) = i.player.avm2() else {
            return JsValue::NULL;
        };
        let active = vm.profiling;
        vm.profiling = enable;
        let rows = js_sys::Array::new();
        if active {
            for (method, ms, calls, counts) in vm.profile().into_iter().take(20) {
                rows.push(&obj(&[
                    ("method", method.into()),
                    ("ms", ms.into()),
                    ("calls", calls.into()),
                    ("typed", counts.typed.into()),
                    ("cached", counts.cached.into()),
                    ("dynamic", counts.dynamic.into()),
                ]));
            }
        }
        rows.into()
    }

    /// `{ frame, framesLoaded, nodes, draws, bytesIn, firstFrameMs }`.
    pub fn stats(&self) -> JsValue {
        let i = self.inner.borrow();
        let s = i.player.stats();
        obj(&[
            ("frame", s.frame.into()),
            ("framesLoaded", i.player.frames_loaded().into()),
            ("nodes", (s.nodes as u32).into()),
            ("draws", (s.draw_commands as u32).into()),
            ("bytesIn", (i.player.bytes_in() as f64).into()),
            ("firstFrameMs", i.first_frame_ms.map(JsValue::from).unwrap_or(JsValue::NULL)),
        ])
    }

    /// Stops the movie and draws page `page` (0-based) of the library's
    /// contact sheet (`flint_core::sheet`). Call it once the movie has
    /// loaded. Returns null while images are still decoding (call again
    /// next frame), else `{ pages, cell, label, cells: [{ id, kind, ratio,
    /// scale, x, y }] }` in page pixels. `only` (a character id, or
    /// undefined) draws that character's cells alone.
    pub fn render_library(&self, page: u32, only: Option<u32>) -> JsValue {
        use flint_core::sheet;
        let mut i = self.inner.borrow_mut();
        i.sheet = true;
        if let Some(a) = &i.audio {
            a.suspend();
        }
        i.playing = false;
        i.fit();
        let vp = Viewport { width_px: i.size.0, height_px: i.size.1, dpr: i.dpr };
        let Some(cells) = i.player.render_sheet(page as usize, only, vp) else {
            return JsValue::NULL;
        };
        let pages = sheet::page_count(&sheet::items(i.player.library()));
        let list = js_sys::Array::new();
        for c in &cells {
            list.push(&obj(&[
                ("id", c.item.id.into()),
                ("kind", c.item.kind.name().into()),
                ("ratio", c.item.ratio.into()),
                ("scale", c.scale.into()),
                ("x", c.x.into()),
                ("y", c.y.into()),
            ]));
        }
        obj(&[
            ("pages", (pages as u32).into()),
            ("cell", sheet::CELL.into()),
            ("label", sheet::LABEL.into()),
            ("cells", list.into()),
        ])
    }

    pub fn destroy(&self) {
        let mut i = self.inner.borrow_mut();
        if !i.destroyed {
            i.player.flush_shared_objects();
        }
        i.destroyed = true;
        for l in std::mem::take(&mut i.listeners) {
            l.remove();
        }
        if let (Some(id), Some(w)) = (i.raf_id.take(), web_sys::window()) {
            let _ = w.cancel_animation_frame(id);
        }
        i.raf = None;
        if let Some(a) = i.audio.take() {
            a.close();
        }
        if let Some(t) = i.textarea.take() {
            input::remove_textarea(&t);
        }
    }
}

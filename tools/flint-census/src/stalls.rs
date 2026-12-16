//! `flint-census stalls [--game <id|all>] [--decode-ms 40] [--secs 60]`:
//! plays games headlessly at 60 page frames a second and reports the page
//! frames where the player stalls: its own work (scripts and timeline,
//! building the draw list, first-time shape tessellation) and frames held
//! for JPEGs a simulated browser decoder is still decoding (`--decode-ms`
//! each, four at a time). Games with a recorded playthrough in
//! `tools/bench/scripts` replay it; the rest run untouched.
//! Times are native: the browser's are some multiple of them.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;
use std::time::Instant;

use flint_core::bitmap::{ImageDecoder, Rgba8Image};
use flint_core::library::{CharacterId, ShapeDef};
use flint_core::render::{
    BitmapHandle, BitmapLookup, Command, CommandList, RenderBackend, ShapeHandle, Viewport, bucket_scale,
};
use flint_core::{Player, PlayerConfig, Request};
use flint_render::tess::{ShapeSource, Tessellator};

const PAGE_MS: f64 = 1000.0 / 60.0;
/// The player's wait for images before it draws without them.
const TIMEOUT_MS: f64 = flint_core::IMAGE_WAIT_MS;
const AT_ONCE: usize = 4;

/// A decoder that takes `ms` per picture, `AT_ONCE` side by side, on the
/// simulated clock.
struct SimDecoder {
    now: Rc<Cell<f64>>,
    ms: f64,
    slots: [f64; AT_ONCE],
    jobs: Vec<(f64, CharacterId, u32, u32)>,
    count: Rc<Cell<u32>>,
}

/// A JPEG's size from its frame header.
fn jpeg_size(b: &[u8]) -> (u32, u32) {
    let mut i = 0;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        if (0xC0..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
            return (w.max(1), h.max(1));
        }
        if m == 0xD8 || m == 0xFF || (0xD0..=0xD7).contains(&m) || m == 0x01 {
            i += if m == 0xFF { 1 } else { 2 };
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        i += 2 + len;
    }
    (1, 1)
}

impl ImageDecoder for SimDecoder {
    fn decode_jpeg(&mut self, id: CharacterId, jpeg: Vec<u8>, _alpha: Option<Vec<u8>>) {
        let (w, h) = jpeg_size(&jpeg);
        let now = self.now.get();
        let slot = (0..AT_ONCE).min_by(|a, b| self.slots[*a].total_cmp(&self.slots[*b])).unwrap_or(0);
        let done = self.slots[slot].max(now) + self.ms;
        self.slots[slot] = done;
        self.jobs.push((done, id, w, h));
        self.count.set(self.count.get() + 1);
    }
    fn poll(&mut self) -> Vec<(CharacterId, Rgba8Image)> {
        let now = self.now.get();
        let mut out = Vec::new();
        self.jobs.retain(|(t, id, w, h)| {
            if *t <= now {
                out.push((*id, Rgba8Image { width: *w, height: *h, premultiplied: vec![0; (*w * *h * 4) as usize] }));
                false
            } else {
                true
            }
        });
        out
    }
}

/// Keeps shapes and tessellates each (shape, scale bucket) the first time
/// it is drawn, as the WebGL backend does, timing it.
struct TessBackend {
    shapes: Vec<ShapeSource>,
    done: HashSet<(u32, u8)>,
    tess: Tessellator,
    ms: Rc<Cell<f64>>,
    next_bitmap: u32,
}

impl RenderBackend for TessBackend {
    fn register_shape(&mut self, shape: &ShapeDef, library: &dyn BitmapLookup) -> ShapeHandle {
        self.shapes.push(ShapeSource::new(shape, library));
        ShapeHandle(self.shapes.len() as u32 - 1)
    }
    fn register_bitmap(&mut self, _: &Rgba8Image) -> BitmapHandle {
        self.next_bitmap += 1;
        BitmapHandle(self.next_bitmap)
    }
    fn submit(&mut self, list: &CommandList) {
        let t = Instant::now();
        for c in &list.commands {
            if let Command::DrawShape { shape, bucket, .. } = c {
                if self.done.insert((shape.0, *bucket)) {
                    if let Some(src) = self.shapes.get(shape.0 as usize) {
                        let _ = self.tess.tessellate(src, bucket_scale(*bucket));
                    }
                }
            }
        }
        self.ms.set(self.ms.get() + t.elapsed().as_secs_f64() * 1000.0);
    }
    fn resize(&mut self, _: u32, _: u32) {}
}

/// An audio output that keeps nothing (the browser's copies PCM into an
/// AudioBuffer; MP3 decodes off the main thread).
struct NullAudio(u32);

impl flint_audio::AudioBackend for NullAudio {
    fn register_sound(&mut self, _: flint_audio::Decodable) -> flint_audio::SoundHandle {
        self.0 += 1;
        self.0
    }
    fn start(&mut self, _: flint_audio::SoundHandle, _: &flint_audio::StartOpts) -> flint_audio::InstanceId {
        self.0 += 1;
        self.0
    }
    fn stop(&mut self, _: flint_audio::InstanceId) {}
    fn stop_all(&mut self) {}
    fn set_volume_pan(&mut self, _: flint_audio::InstanceId, _: f32, _: f32) {}
}

/// A recorded input event, in page time and harness pixels.
struct Event {
    t: f64,
    kind: String,
    x: f32,
    y: f32,
    code: u8,
}

fn dom_code(code: &str) -> u8 {
    match code {
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Space" => 32,
        "Enter" => 13,
        "Escape" => 27,
        "ShiftLeft" | "ShiftRight" => 16,
        c if c.starts_with("Key") && c.len() == 4 => c.as_bytes()[3],
        c if c.starts_with("Digit") && c.len() == 6 => c.as_bytes()[5],
        _ => 0,
    }
}

fn script(id: &str) -> (Vec<Event>, (u32, u32)) {
    let path = format!("tools/bench/scripts/{id}.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return (Vec::new(), (800, 600));
    };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let size = (v["size"][0].as_u64().unwrap_or(800) as u32, v["size"][1].as_u64().unwrap_or(600) as u32);
    let events = v["events"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| Event {
                    t: e["t"].as_f64().unwrap_or(0.0),
                    kind: e["type"].as_str().unwrap_or("").to_string(),
                    x: e["x"].as_f64().unwrap_or(0.0) as f32,
                    y: e["y"].as_f64().unwrap_or(0.0) as f32,
                    code: dom_code(e["code"].as_str().unwrap_or("")),
                })
                .collect()
        })
        .unwrap_or_default();
    (events, size)
}

/// One page frame's cost.
#[derive(Clone, Copy, Default)]
struct Page {
    t: f64,
    tick: f64,
    draw: f64,
    tess: f64,
}

impl Page {
    fn work(&self) -> f64 {
        self.tick + self.draw + self.tess
    }
}

fn wall() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

pub fn stalls(id: &str, bytes: &[u8], assets: &std::path::Path, decode_ms: f64, secs: f64) -> String {
    let now = Rc::new(Cell::new(0.0));
    let decodes = Rc::new(Cell::new(0));
    let tess_ms = Rc::new(Cell::new(0.0));
    let mut p = Player::new(PlayerConfig {
        image_decoder: Box::new(SimDecoder { now: now.clone(), ms: decode_ms, slots: [0.0; AT_ONCE], jobs: Vec::new(), count: decodes.clone() }),
        bench: true,
        bench_page_clock: true,
        wall_clock: Some(wall),
        fonts: true,
        url: format!("file:///{id}.swf"),
        ..PlayerConfig::default()
    });
    p.attach_backend(Box::new(TessBackend {
        shapes: Vec::new(),
        done: HashSet::new(),
        tess: Tessellator::default(),
        ms: tess_ms.clone(),
        next_bitmap: 0,
    }));
    p.attach_audio(Box::new(NullAudio(0)));
    let mut out = String::new();
    if let Err(e) = p.push_bytes(bytes).and_then(|_| p.finish_bytes()) {
        let _ = writeln!(out, "{id}: decode: {e}");
        return out;
    }
    let (events, (w, h)) = script(id);
    let vp = Viewport { width_px: w, height_px: h, dpr: 1.0 };
    let end = events.last().map_or(secs * 1000.0, |e| e.t + 3000.0);
    let mut next = 0;
    let mut pages: Vec<Page> = Vec::new();
    let mut held = 0.0f64;
    let mut holds: Vec<(f64, f64)> = Vec::new();
    let mut started_at = None;
    let mut t = 0.0;
    let mut errors = 0;
    let mut fonts: HashMap<String, Vec<u8>> = HashMap::new();
    while t < end {
        t += PAGE_MS;
        now.set(t);
        // Input times count from the first frame, as the harness's from ready.
        let base = started_at.unwrap_or(f64::INFINITY);
        while next < events.len() && base + events[next].t <= t {
            let e = &events[next];
            match e.kind.as_str() {
                "move" => {
                    let (x, y) = p.stage_point(&vp, e.x, e.y);
                    p.mouse_move(x, y);
                }
                "down" => p.mouse_down(),
                "up" => p.mouse_up(),
                "keydown" => p.key_down(e.code, 0),
                "keyup" => p.key_up(e.code, 0),
                _ => {}
            }
            next += 1;
        }
        let profile = std::env::var("PROFILE").is_ok();
        if profile {
            if let Some(vm) = p.avm2() {
                vm.profiling = true;
                let _ = vm.profile();
            }
        }
        let t0 = Instant::now();
        p.tick(PAGE_MS);
        let tick = t0.elapsed().as_secs_f64() * 1000.0;
        if started_at.is_none() && p.started() {
            started_at = Some(t);
        }
        if profile && tick > 50.0 {
            if let Some(vm) = p.avm2() {
                let _ = writeln!(out, "  spike {tick:.0} ms at {:.0} ms:", t - started_at.unwrap_or(0.0));
                for (m, ms, calls, _) in vm.profile().into_iter().take(6) {
                    let _ = writeln!(out, "      {ms:>7.1} ms {calls:>6} calls  {m}");
                }
            }
        }
        let mut page = Page { t, tick, ..Page::default() };
        if p.images_pending() {
            held += PAGE_MS;
        } else {
            if held > 0.0 {
                holds.push((t - held, held));
            }
            held = 0.0;
            tess_ms.set(0.0);
            let t1 = Instant::now();
            p.render(vp);
            page.draw = t1.elapsed().as_secs_f64() * 1000.0;
            p.submit();
            page.tess = tess_ms.get();
        }
        pages.push(page);
        for r in p.take_requests() {
            match r {
                Request::LoadFont { face, file } => {
                    let b = fonts
                        .entry(file.to_string())
                        .or_insert_with(|| std::fs::read(format!("assets/fonts/{file}.ttf")).unwrap_or_default());
                    if !b.is_empty() {
                        let b = b.clone();
                        p.add_device_font(face, &b);
                    }
                }
                Request::Load { id, url, method, .. } => {
                    let file = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
                    let data = std::path::Path::new(file)
                        .file_name()
                        .filter(|_| method == "GET")
                        .and_then(|name| std::fs::read(assets.join(name)).ok());
                    p.load_done(id, data.ok_or_else(|| "offline".into()));
                }
                Request::Error { .. } => errors += 1,
                _ => {}
            }
        }
    }
    if held > 0.0 {
        holds.push((t - held, held));
    }
    let started = started_at.unwrap_or(0.0);
    let mut work: Vec<f64> = pages.iter().map(Page::work).collect();
    work.sort_by(f64::total_cmp);
    let pct = |q: f64| work.get(((work.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(0.0);
    let slow = |ms: f64| pages.iter().filter(|p| p.work() > ms).count();
    let timeouts = holds.iter().filter(|(_, d)| *d >= TIMEOUT_MS).count();
    let held_total: f64 = holds.iter().map(|h| h.1).sum();
    let longest = holds.iter().map(|h| h.1).fold(0.0, f64::max);
    let _ = writeln!(
        out,
        "{id}: {} pages{} | work p50 {:.1} p99 {:.1} max {:.1} ms, >16ms {} >33ms {} | jpegs {} | held {} times, {:.0} ms in all, longest {:.0} ms, timeouts {}{}",
        pages.len(),
        if events.is_empty() { " (no script)" } else { "" },
        pct(0.5),
        pct(0.99),
        work.last().copied().unwrap_or(0.0),
        slow(16.0),
        slow(33.0),
        decodes.get(),
        holds.len(),
        held_total,
        longest,
        timeouts,
        if errors > 0 { format!(" | {errors} script errors") } else { String::new() },
    );
    let mut worst: Vec<&Page> = pages.iter().filter(|p| p.work() > 16.0).collect();
    worst.sort_by(|a, b| b.work().total_cmp(&a.work()));
    for pg in worst.iter().take(6) {
        let _ = writeln!(
            out,
            "    at {:>6.0} ms: {:>6.1} ms (scripts+timeline {:.1}, draw list {:.1}, tessellation {:.1})",
            pg.t - started,
            pg.work(),
            pg.tick,
            pg.draw,
            pg.tess
        );
    }
    let mut long: Vec<&(f64, f64)> = holds.iter().filter(|h| h.1 >= 100.0).collect();
    long.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (at, d) in long.iter().take(6) {
        let _ = writeln!(out, "    held for pictures at {:>6.0} ms for {:.0} ms", at - started, d);
    }
    out
}

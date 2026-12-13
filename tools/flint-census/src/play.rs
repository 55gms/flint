//! `flint-census play --game <id> --frames N [--input "f:op:args;..."]`:
//! runs a game natively in bench mode (fixed clock, seeded random) and
//! prints its trace output, script errors and, at the end, the display
//! tree. Input ops, applied before frame f: `m:x,y` (move, stage px),
//! `d` (down), `u` (up), `c:x,y` (move, down, up), `k:code` (key press), `kd:code`, `ku:code`,
//! `t:text` (type).
//! Requests for assets use files cached in corpus/net/<id> by basename.
//! A debugging aid for the player; it draws nothing.

use flint_audio::{AudioBackend, Decodable, InstanceId, SoundHandle, StartOpts};
use flint_core::display::{NodeId, NodeKind};
use std::cell::RefCell;
use std::rc::Rc;
use flint_core::{Player, PlayerConfig, Request};
use std::fmt::Write;

/// An audio backend that only logs what it is asked.
struct LogAudio {
    log: Rc<RefCell<Vec<String>>>,
    next: u32,
    sounds: u32,
}

impl AudioBackend for LogAudio {
    fn register_sound(&mut self, sound: Decodable) -> SoundHandle {
        let h = self.sounds;
        self.sounds += 1;
        let what = match &sound {
            Decodable::Pcm(p) => {
                let peak = p.samples.iter().fold(0f32, |a, v| a.max(v.abs()));
                let rms = (p.samples.iter().map(|v| (v * v) as f64).sum::<f64>() / p.samples.len().max(1) as f64).sqrt();
                let clipped = p.samples.iter().filter(|v| v.abs() >= 0.999).count();
                format!("pcm {} Hz x{} {} frames peak {peak:.3} rms {rms:.3} clipped {clipped}", p.rate, p.channels, p.frames())
            }
            Decodable::Mp3(b) => format!("mp3 {} bytes", b.len()),
            Decodable::Silent => "silent".to_string(),
        };
        self.log.borrow_mut().push(format!("register #{h}: {what}"));
        h
    }
    fn start(&mut self, sound: SoundHandle, o: &StartOpts) -> InstanceId {
        let id = self.next;
        self.next += 1;
        self.log.borrow_mut().push(format!(
            "start #{sound} as {id}: in {:.0} ms out {:?} loops {} vol {:.2} pan {:.2} env {}",
            o.in_ms,
            o.out_ms,
            o.loops,
            o.volume,
            o.pan,
            o.envelope.len()
        ));
        id
    }
    fn stop(&mut self, id: InstanceId) {
        self.log.borrow_mut().push(format!("stop {id}"));
    }
    fn stop_all(&mut self) {
        self.log.borrow_mut().push("stop all".to_string());
    }
    fn set_volume_pan(&mut self, id: InstanceId, volume: f32, pan: f32) {
        self.log.borrow_mut().push(format!("mix {id}: vol {volume:.2} pan {pan:.2}"));
    }
}

/// Storage that logs writes, for checking SharedObject saves.
struct LogStorage {
    map: Rc<RefCell<std::collections::BTreeMap<String, String>>>,
    log: Rc<RefCell<Vec<String>>>,
}

impl flint_core::storage::Storage for LogStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.map.borrow().get(key).cloned()
    }
    fn set(&mut self, key: &str, value: &str) -> bool {
        self.log.borrow_mut().push(format!("set {key} ({} chars)", value.len()));
        self.map.borrow_mut().insert(key.to_string(), value.to_string());
        true
    }
    fn remove(&mut self, key: &str) {
        self.log.borrow_mut().push(format!("remove {key}"));
        self.map.borrow_mut().remove(key);
    }
}

/// Runs a game for `frames` frames with scripted input. `url` is the
/// movie URL (SharedObject keys); `seed` is localStorage-style JSON
/// (`{"key": "base64"}`) the storage starts with.
pub fn play(
    bytes: &[u8],
    frames: u32,
    input: &str,
    depth: usize,
    url: &str,
    seed: Option<&str>,
    assets: &std::path::Path,
    profile: bool,
) -> String {
    fn wall() -> f64 {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1000.
    }
    let map = Rc::new(RefCell::new(std::collections::BTreeMap::new()));
    if let Some(Ok(serde_json::Value::Object(m))) = seed.map(serde_json::from_str::<serde_json::Value>) {
        for (k, v) in m {
            if let Some(v) = v.as_str() {
                map.borrow_mut().insert(k, v.to_string());
            }
        }
    }
    let store_log = Rc::new(RefCell::new(Vec::new()));
    let mut p = Player::new(PlayerConfig {
        bench: true,
        wall_clock: profile.then_some(wall),
        fonts: true,
        url: url.to_string(),
        storage: Box::new(LogStorage { map: map.clone(), log: store_log.clone() }),
        ..PlayerConfig::default()
    });
    let audio_log = Rc::new(RefCell::new(Vec::new()));
    p.attach_audio(Box::new(LogAudio { log: audio_log.clone(), next: 1, sounds: 0 }));
    let mut out = String::new();
    if let Err(e) = p.push_bytes(bytes).and_then(|_| p.finish_bytes()) {
        let _ = writeln!(out, "decode: {e}");
    }
    let mut ops: Vec<(u32, String)> = input
        .split(';')
        .filter(|s| !s.trim().is_empty())
        .filter_map(|s| {
            let (f, op) = s.trim().split_once(':')?;
            Some((f.parse().ok()?, op.to_string()))
        })
        .collect();
    ops.sort_by_key(|o| o.0);
    p.tick(0.0);
    for f in 1..=frames {
        if profile {
            if let Some(vm) = p.avm2() {
                vm.profiling = true;
            }
        }
        for (_, op) in ops.iter().filter(|o| o.0 == f) {
            let (name, args) = op.split_once(':').unwrap_or((op, ""));
            let nums: Vec<f32> = args.split(',').filter_map(|n| n.trim().parse().ok()).collect();
            match name {
                "m" if nums.len() == 2 => p.mouse_move(nums[0], nums[1]),
                "d" => p.mouse_down(),
                "u" => p.mouse_up(),
                "c" if nums.len() == 2 => {
                    p.mouse_move(nums[0], nums[1]);
                    p.mouse_down();
                    p.mouse_up();
                }
                "k" if !nums.is_empty() => {
                    p.key_down(nums[0] as u8, 0);
                    p.key_up(nums[0] as u8, 0);
                }
                "t" => {
                    for c in args.chars() {
                        let k = c.to_ascii_uppercase() as u8;
                        p.key_down(k, c as u32);
                        p.key_up(k, c as u32);
                    }
                }
                "kd" if !nums.is_empty() => p.key_down(nums[0] as u8, 0),
                "ku" if !nums.is_empty() => p.key_up(nums[0] as u8, 0),
                _ => {
                    let _ = writeln!(out, "bad op {op}");
                }
            }
        }
        p.step();
        // Timers run between frames.
        p.tick(0.0);
        for l in audio_log.borrow_mut().drain(..) {
            let _ = writeln!(out, "[{f}] audio {l}");
        }
        for l in store_log.borrow_mut().drain(..) {
            let _ = writeln!(out, "[{f}] storage {l}");
        }
        for r in p.take_requests() {
            let _ = match r {
                Request::Trace(t) => writeln!(out, "[{f}] trace {t}"),
                Request::Error { kind, message } => writeln!(out, "[{f}] error {kind}: {message}"),
                Request::LoadFont { face, file } => {
                    match std::fs::read(format!("assets/fonts/{file}.ttf")) {
                        Ok(b) => p.add_device_font(face, &b),
                        Err(e) => {
                            let _ = writeln!(out, "font {file}: {e}");
                        }
                    }
                    Ok(())
                }
                Request::Load { id, url, method, .. } => {
                    // A movie only has access to its own cached responses.
                    let file = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
                    let data = std::path::Path::new(file).file_name()
                        .filter(|_| method == "GET")
                        .and_then(|name| std::fs::read(assets.join(name)).ok());
                    let status = if data.is_some() { "cached" } else { "failed: offline" };
                    p.load_done(id, data.ok_or_else(|| "offline".into()));
                    writeln!(out, "[{f}] load {method} {url} ({status})")
                }
                other => writeln!(out, "[{f}] {other:?}"),
            };
        }
    }
    if profile {
        if let Some(vm) = p.avm2() {
            for (method, ms, calls, c) in vm.profile().into_iter().take(20) {
                let _ = writeln!(out, "profile {ms:.3} {calls} {} {} {} {method}", c.typed, c.cached, c.dynamic);
            }
        }
    }
    p.flush_shared_objects();
    for l in store_log.borrow_mut().drain(..) {
        let _ = writeln!(out, "[end] storage {l}");
    }
    for (k, v) in map.borrow().iter() {
        let _ = writeln!(out, "stored {k} = {v}");
    }
    let _ = writeln!(out, "frame {} nodes {}", p.frame(), p.tree().len());
    tree(&mut out, &p, p.tree().root(), 0, depth);
    out
}

fn tree(out: &mut String, p: &Player, id: NodeId, level: usize, max: usize) {
    let Some(n) = p.tree().get(id) else { return };
    let kind = match &n.kind {
        NodeKind::Clip(c) => format!("clip {} f{}{}", c.sprite, c.frame, if c.playing { "" } else { " stopped" }),
        NodeKind::EditText(_) => match &n.text {
            Some(t) => {
                let f = t.format_at(0);
                format!(
                    "EditText {:?}{} [{} {}px #{:06x}{}{} box {:.0},{:.0} {:.0}x{:.0}]",
                    t.text().chars().take(60).collect::<String>(),
                    t.variable.as_ref().map(|v| format!(" var={v}")).unwrap_or_default(),
                    f.font,
                    f.size,
                    f.color,
                    if t.embed_fonts { " embed" } else { "" },
                    if t.html { " html" } else { "" },
                    t.bounds.x0 / 20.0,
                    t.bounds.y0 / 20.0,
                    (t.bounds.x1 - t.bounds.x0) / 20.0,
                    (t.bounds.y1 - t.bounds.y0) / 20.0
                )
            }
            None => "EditText".to_string(),
        },
        k => format!("{k:?}"),
    };
    let m = &n.matrix;
    let _ = writeln!(
        out,
        "{}{} {} {:?} at ({:.1},{:.1}){}{}",
        "  ".repeat(level),
        n.depth,
        kind,
        n.name.as_deref().unwrap_or(""),
        m.tx / 20.0,
        m.ty / 20.0,
        if n.visible { "" } else { " hidden" },
        if n.cxform.mult[3] != 1.0 { format!(" alpha {:.2}", n.cxform.mult[3]) } else { String::new() },
    );
    if level < max {
        for c in p.tree().children(id) {
            tree(out, p, c, level + 1, max);
        }
    }
}

//! WebAudio output. Each instance is an `AudioBufferSourceNode` through an
//! envelope gain, a volume gain and a stereo panner into a master gain.
//! PCM, ADPCM and Nellymoser arrive decoded; MP3 goes to
//! `decodeAudioData`, and instances started before it finishes begin late,
//! at the offset they would have reached.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use flint_audio::{AudioBackend, Decodable, InstanceId, SoundHandle, StartOpts};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

enum Slot {
    Ready(web_sys::AudioBuffer),
    Pending,
    Silent,
}

struct Inst {
    sound: SoundHandle,
    opts: StartOpts,
    /// Wall-clock seconds when the instance was asked to start: the context
    /// clock stands still while the browser holds audio back.
    t0: f64,
    gain: web_sys::GainNode,
    pan: Option<web_sys::StereoPannerNode>,
    src: Option<web_sys::AudioBufferSourceNode>,
    _ended: Option<Closure<dyn FnMut()>>,
}

/// The browser must not call `_ended` once it is gone: a stopped source
/// still fires `ended`, later.
impl Drop for Inst {
    fn drop(&mut self) {
        if let Some(src) = &self.src {
            sched(src).set_onended(None);
        }
    }
}

struct Shared {
    ctx: web_sys::AudioContext,
    master: web_sys::GainNode,
    sounds: Vec<Slot>,
    instances: HashMap<InstanceId, Inst>,
    next: InstanceId,
    muted: bool,
    sound_started: bool,
}

/// The backend given to the player.
pub struct WebAudio(Rc<RefCell<Shared>>);

/// What the page keeps to resume or suspend the context.
#[derive(Clone)]
pub struct AudioControl(Weak<RefCell<Shared>>);

impl AudioControl {
    /// Browsers start audio contexts suspended until a user gesture. Sounds
    /// asked for meanwhile start once it runs, where they would have got to.
    pub fn resume(&self) {
        let Some(s) = self.0.upgrade() else { return };
        let Ok(s) = s.try_borrow() else { return };
        if s.ctx.state() == web_sys::AudioContextState::Running {
            return;
        }
        let Ok(promise) = s.ctx.resume() else { return };
        let weak = self.0.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if wasm_bindgen_futures::JsFuture::from(promise).await.is_err() {
                return;
            }
            let Some(shared) = weak.upgrade() else { return };
            let Ok(mut s) = shared.try_borrow_mut() else { return };
            let waiting: Vec<InstanceId> =
                s.instances.iter().filter(|(_, i)| i.src.is_none()).map(|(id, _)| *id).collect();
            for id in waiting {
                s.play(id, &weak);
            }
        });
    }

    pub fn suspend(&self) {
        if let Some(s) = self.0.upgrade() {
            if let Ok(s) = s.try_borrow() {
                let _ = s.ctx.suspend();
            }
        }
    }

    pub fn close(&self) {
        if let Some(s) = self.0.upgrade() {
            if let Ok(mut s) = s.try_borrow_mut() {
                for (_, i) in s.instances.drain() {
                    if let Some(src) = &i.src {
                        let _ = sched(src).stop();
                    }
                }
                let _ = s.ctx.close();
            }
        }
    }

    /// True once the game has started a sound while the AudioContext is still
    /// suspended waiting for a user gesture.
    pub fn needs_gesture(&self) -> bool {
        self.0
            .upgrade()
            .and_then(|s| s.try_borrow().ok().map(|s| s.sound_started && s.ctx.state() == web_sys::AudioContextState::Suspended))
            .unwrap_or(false)
    }

    pub fn is_muted(&self) -> bool {
        self.0.upgrade().and_then(|s| s.try_borrow().ok().map(|s| s.muted)).unwrap_or(false)
    }
}

impl WebAudio {
    pub fn new() -> Option<(WebAudio, AudioControl)> {
        let ctx = web_sys::AudioContext::new().ok()?;
        let master = ctx.create_gain().ok()?;
        master.connect_with_audio_node(&ctx.destination()).ok()?;
        let s = Rc::new(RefCell::new(Shared {
            ctx,
            master,
            sounds: Vec::new(),
            instances: HashMap::new(),
            next: 1,
            muted: false,
            sound_started: false,
        }));
        let c = AudioControl(Rc::downgrade(&s));
        Some((WebAudio(s), c))
    }
}

fn wall_now() -> f64 {
    js_sys::Date::now() / 1000.0
}

fn sched(src: &web_sys::AudioBufferSourceNode) -> &web_sys::AudioScheduledSourceNode {
    src.as_ref()
}

fn pcm_buffer(ctx: &web_sys::AudioContext, p: &flint_audio::Pcm) -> Option<web_sys::AudioBuffer> {
    let ch = p.channels.max(1) as usize;
    let frames = p.frames();
    if frames == 0 {
        return None;
    }
    let buf = ctx.create_buffer(ch as u32, frames as u32, p.rate.max(3000) as f32).ok()?;
    let mut plane = vec![0f32; frames];
    for c in 0..ch {
        for (i, v) in plane.iter_mut().enumerate() {
            *v = p.samples[i * ch + c];
        }
        buf.copy_to_channel(&plane, c as i32).ok()?;
    }
    Some(buf)
}

impl Shared {
    /// Starts instance `id`'s source, `late` seconds after it was asked
    /// for.
    fn play(&mut self, id: InstanceId, me: &Weak<RefCell<Shared>>) {
        let now = self.ctx.current_time();
        let Some(inst) = self.instances.get(&id) else {
            return;
        };
        let Some(Slot::Ready(buf)) = self.sounds.get(inst.sound as usize) else {
            return;
        };
        let late = (wall_now() - inst.t0).max(0.0);
        let dur = buf.duration();
        let o = &inst.opts;
        let in_s = (o.in_ms / 1000.0).clamp(0.0, dur);
        let out_s = o.out_ms.map(|m| m / 1000.0).unwrap_or(dur).clamp(in_s, dur);
        let pass = out_s - in_s;
        let loops = o.loops.max(1) as f64;
        let total = pass * loops;
        if pass <= 0.0 || late >= total {
            if let Some(i) = self.instances.remove(&id) {
                let _ = i.gain.disconnect();
            }
            return;
        }
        // Held back until the context runs (see `AudioControl::resume`):
        // started now, every one would sound at once on the first click.
        if self.ctx.state() != web_sys::AudioContextState::Running {
            return;
        }
        let Ok(src) = self.ctx.create_buffer_source() else {
            return;
        };
        src.set_buffer(Some(buf));
        let Ok(env) = self.ctx.create_gain() else {
            return;
        };
        // The envelope (first pass): left/right levels averaged.
        if !o.envelope.is_empty() {
            let g = env.gain();
            let start = now - late;
            let first = &o.envelope[0];
            let _ = g.set_value_at_time((first.left + first.right) * 0.5, now);
            for p in &o.envelope {
                let t = start + p.ms / 1000.0;
                if t > now {
                    let _ = g.linear_ramp_to_value_at_time((p.left + p.right) * 0.5, t);
                }
            }
        }
        if src.connect_with_audio_node(&env).is_err() || env.connect_with_audio_node(&inst.gain).is_err() {
            return;
        }
        let offset = in_s + late % pass;
        let r = if loops > 1.0 {
            src.set_loop(true);
            src.set_loop_start(in_s);
            src.set_loop_end(out_s);
            src.start_with_when_and_grain_offset(0.0, offset).and_then(|_| sched(&src).stop_with_when(now + total - late))
        } else {
            src.start_with_when_and_grain_offset_and_grain_duration(0.0, offset, out_s - offset)
        };
        if r.is_err() {
            return;
        }
        let weak = me.clone();
        let ended = Closure::<dyn FnMut()>::new(move || {
            if let Some(s) = weak.upgrade() {
                if let Ok(mut s) = s.try_borrow_mut() {
                    if let Some(i) = s.instances.remove(&id) {
                        let _ = i.gain.disconnect();
                    }
                }
            }
        });
        sched(&src).set_onended(Some(ended.as_ref().unchecked_ref()));
        if let Some(inst) = self.instances.get_mut(&id) {
            inst.src = Some(src);
            inst._ended = Some(ended);
        }
    }

    fn set_mix(&self, inst: &Inst, volume: f32, pan: f32) {
        inst.gain.gain().set_value(volume);
        if let Some(p) = &inst.pan {
            p.pan().set_value(pan);
        }
    }
}

impl AudioBackend for WebAudio {
    fn register_sound(&mut self, sound: Decodable) -> SoundHandle {
        let mut s = self.0.borrow_mut();
        let h = s.sounds.len() as SoundHandle;
        match sound {
            Decodable::Pcm(p) => {
                let slot = pcm_buffer(&s.ctx, &p).map(Slot::Ready).unwrap_or(Slot::Silent);
                s.sounds.push(slot);
            }
            Decodable::Silent => s.sounds.push(Slot::Silent),
            Decodable::Mp3(bytes) => {
                if bytes.is_empty() {
                    s.sounds.push(Slot::Silent);
                    return h;
                }
                s.sounds.push(Slot::Pending);
                let arr = js_sys::Uint8Array::from(&bytes[..]);
                let promise = s.ctx.decode_audio_data(&arr.buffer());
                let weak = Rc::downgrade(&self.0);
                if let Ok(promise) = promise {
                    wasm_bindgen_futures::spawn_local(async move {
                        let r = wasm_bindgen_futures::JsFuture::from(promise).await;
                        let Some(shared) = weak.upgrade() else {
                            return;
                        };
                        let Ok(mut s) = shared.try_borrow_mut() else {
                            return;
                        };
                        let slot = match r.ok().and_then(|v| v.dyn_into::<web_sys::AudioBuffer>().ok()) {
                            Some(b) => Slot::Ready(b),
                            None => Slot::Silent,
                        };
                        let ready = matches!(slot, Slot::Ready(_));
                        if let Some(x) = s.sounds.get_mut(h as usize) {
                            *x = slot;
                        }
                        let waiting: Vec<InstanceId> =
                            s.instances.iter().filter(|(_, i)| i.sound == h && i.src.is_none()).map(|(id, _)| *id).collect();
                        for id in waiting {
                            if ready {
                                s.play(id, &weak);
                            } else {
                                s.instances.remove(&id);
                            }
                        }
                    });
                } else {
                    s.sounds[h as usize] = Slot::Silent;
                }
            }
        }
        h
    }

    fn start(&mut self, sound: SoundHandle, opts: &StartOpts) -> InstanceId {
        let weak = Rc::downgrade(&self.0);
        let mut s = self.0.borrow_mut();
        let id = s.next;
        s.next = s.next.wrapping_add(1).max(1);
        if matches!(s.sounds.get(sound as usize), None | Some(Slot::Silent)) {
            return id;
        }
        s.sound_started = true;
        let Ok(gain) = s.ctx.create_gain() else {
            return id;
        };
        let pan = s.ctx.create_stereo_panner().ok();
        let ok = match &pan {
            Some(p) => gain.connect_with_audio_node(p).is_ok() && p.connect_with_audio_node(&s.master).is_ok(),
            None => gain.connect_with_audio_node(&s.master).is_ok(),
        };
        if !ok {
            return id;
        }
        let inst = Inst { sound, opts: opts.clone(), t0: wall_now(), gain, pan, src: None, _ended: None };
        s.set_mix(&inst, opts.volume, opts.pan);
        s.instances.insert(id, inst);
        if matches!(s.sounds.get(sound as usize), Some(Slot::Ready(_))) {
            s.play(id, &weak);
        }
        id
    }

    fn stop(&mut self, id: InstanceId) {
        let mut s = self.0.borrow_mut();
        if let Some(i) = s.instances.remove(&id) {
            if let Some(src) = &i.src {
                let _ = sched(src).stop();
            }
            let _ = i.gain.disconnect();
        }
    }

    fn stop_all(&mut self) {
        let mut s = self.0.borrow_mut();
        for (_, i) in s.instances.drain() {
            if let Some(src) = &i.src {
                let _ = sched(src).stop();
            }
            let _ = i.gain.disconnect();
        }
    }

    fn set_volume_pan(&mut self, id: InstanceId, volume: f32, pan: f32) {
        let s = self.0.borrow();
        if let Some(i) = s.instances.get(&id) {
            s.set_mix(i, volume, pan);
        }
    }

    fn set_muted(&mut self, muted: bool) {
        let mut s = self.0.borrow_mut();
        s.muted = muted;
        s.master.gain().set_value(if muted { 0.0 } else { 1.0 });
    }
}

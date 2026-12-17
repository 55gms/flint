//! Sound in the player: event sounds (StartSound tags, button sounds, the
//! Sound class), timeline streams, and sound transforms. Timing lives
//! here, on the player's clock: which instances play, where they are and
//! when they finish (onSoundComplete), so scripts behave the same with or
//! without an output backend. The backend only makes the noise.

// Without AVM1 nothing calls the script-facing half.
#![cfg_attr(not(feature = "avm1"), allow(dead_code))]

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use flint_audio::stream::Assembled;
use flint_audio::{AudioBackend, Decodable, EnvPoint, InstanceId, SoundFormat, SoundHandle, StartOpts};
use flint_swf::SoundInfo;

use crate::Player;
use crate::display::{NodeId, NodeKind};
use crate::library::{Character, CharacterId, SoundDef};

/// A sound a timeline asked for this frame.
#[derive(Debug, Clone)]
pub(crate) enum SoundCmd {
    /// StartSound (or a button transition): play or stop an event sound.
    Event { node: NodeId, id: CharacterId, info: SoundInfo },
    /// A clip entered a frame with a stream block.
    Stream { node: NodeId, sprite: CharacterId, frame: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Event(CharacterId),
    /// A timeline's stream (0 is the root).
    Stream(CharacterId),
}

#[derive(Debug)]
struct Instance {
    id: u32,
    key: Key,
    owner: Option<NodeId>,
    backend: Option<InstanceId>,
    start_ms: f64,
    in_ms: f64,
    /// One pass, ms.
    pass_ms: f64,
    loops: u32,
}

impl Instance {
    fn end_ms(&self) -> f64 {
        self.start_ms + self.pass_ms * self.loops.max(1) as f64
    }
}

#[derive(Debug, Clone, Copy)]
struct StreamPlay {
    instance: u32,
    sprite: CharacterId,
    /// The last frame whose block was played through.
    last_frame: u16,
}

pub(crate) struct Audio {
    pub backend: Option<Box<dyn AudioBackend>>,
    handles: HashMap<Key, SoundHandle>,
    streams_built: HashMap<CharacterId, Rc<Assembled>>,
    instances: Vec<Instance>,
    next_id: u32,
    /// Instances that ended since scripts last asked.
    pub finished: Vec<u32>,
    /// Sound transforms set by scripts: owner clip → (volume %, pan %).
    transforms: HashMap<NodeId, (f64, f64)>,
    /// `new Sound()` with no target: every sound.
    global: (f64, f64),
    /// Instances with a volume and pan (1 = 100%) of their own: those of
    /// ActionScript 3's SoundChannels.
    mixes: HashMap<u32, (f64, f64)>,
    streams: HashMap<NodeId, StreamPlay>,
    pub cmds: Vec<SoundCmd>,
    /// Event sounds to register ahead of use (a few per frame), so the
    /// page's decoding is done before they first play.
    pub preload: VecDeque<CharacterId>,
}

impl Default for Audio {
    fn default() -> Self {
        Audio {
            backend: None,
            handles: HashMap::new(),
            streams_built: HashMap::new(),
            instances: Vec::new(),
            next_id: 1,
            finished: Vec::new(),
            transforms: HashMap::new(),
            global: (100.0, 0.0),
            mixes: HashMap::new(),
            streams: HashMap::new(),
            cmds: Vec::new(),
            preload: VecDeque::new(),
        }
    }
}

#[cfg(feature = "avm2")]
impl Audio {
    /// An instance's channel is done with it.
    pub fn forget(&mut self, instance: u32) {
        self.mixes.remove(&instance);
    }
}

fn format_of(d: &SoundDef) -> SoundFormat {
    SoundFormat::from_swf(d.format, d.rate, d.is_16bit, d.stereo)
}

/// A DefineSound's length, ms.
fn sound_len_ms(d: &SoundDef) -> f64 {
    let f = format_of(d);
    let rate = match f.codec {
        flint_audio::Codec::Nellymoser8k => 8000,
        flint_audio::Codec::Nellymoser16k => 16000,
        _ => f.rate,
    };
    d.sample_count as f64 * 1000.0 / rate.max(1) as f64
}

/// Time a frame gives to decoding sounds ahead of their first play.
const PRELOAD_MS: f64 = 4.0;

/// SOUNDINFO positions are 44.1 kHz sample counts.
fn samples44_ms(s: u32) -> f64 {
    s as f64 / 44.1
}

impl Player {
    /// The page's audio output. Without one, sounds still "play" on the
    /// player's clock (positions, onSoundComplete), silently.
    pub fn attach_audio(&mut self, backend: Box<dyn AudioBackend>) {
        self.audio.backend = Some(backend);
        self.audio.handles.clear();
    }

    pub fn audio_backend_mut(&mut self) -> Option<&mut (dyn AudioBackend + 'static)> {
        self.audio.backend.as_deref_mut()
    }

    fn sound_def(&self, id: CharacterId) -> Option<Rc<SoundDef>> {
        match self.library.get(id) {
            Some(Character::Sound(s)) => Some(s.clone()),
            _ => None,
        }
    }

    /// The backend handle for a sound, registering it on first use.
    fn handle(&mut self, key: Key) -> Option<SoundHandle> {
        if let Some(h) = self.audio.handles.get(&key) {
            return Some(*h);
        }
        let sound = match key {
            Key::Event(id) => {
                let d = self.sound_def(id)?;
                Decodable::event(&format_of(&d), &d.data)
            }
            Key::Stream(sprite) => self.stream_for(sprite)?.sound.clone(),
        };
        let b = self.audio.backend.as_mut()?;
        let h = b.register_sound(sound);
        self.audio.handles.insert(key, h);
        Some(h)
    }

    /// A timeline's joined stream (the root's once it has fully loaded).
    fn stream_for(&mut self, sprite: CharacterId) -> Option<Rc<Assembled>> {
        if let Some(s) = self.audio.streams_built.get(&sprite) {
            return Some(s.clone());
        }
        let def = if sprite == 0 {
            if !self.complete {
                return None;
            }
            self.root.stream.clone()?
        } else {
            match self.library.get(sprite) {
                Some(Character::Sprite(s)) => s.stream.clone()?,
                _ => return None,
            }
        };
        let format = SoundFormat::from_swf(def.format, def.rate, def.is_16bit, def.stereo);
        let blocks: Vec<(u16, &[u8])> = def.blocks.iter().map(|(f, b)| (*f, &b[..])).collect();
        let a = Rc::new(flint_audio::stream::assemble(&format, &blocks));
        self.audio.streams_built.insert(sprite, a.clone());
        Some(a)
    }

    /// Volume (1 = 100%) and pan (-1..1) for sounds owned by `owner`: the
    /// transforms of the owner and its ancestors times the global one.
    fn mix_for(&self, owner: Option<NodeId>) -> (f32, f32) {
        let mut vol = self.audio.global.0 / 100.0;
        let mut pan = None;
        let mut cur = owner;
        let mut n = 0;
        while let Some(c) = cur {
            if let Some((v, p)) = self.audio.transforms.get(&c) {
                vol *= v / 100.0;
                pan.get_or_insert(*p);
            }
            cur = self.tree.get(c).and_then(|n| n.parent);
            n += 1;
            if n > 256 {
                break;
            }
        }
        let pan = pan.unwrap_or(self.audio.global.1);
        (vol.max(0.0) as f32, (pan / 100.0).clamp(-1.0, 1.0) as f32)
    }

    /// The mix of one instance.
    fn instance_mix(&self, i: &Instance) -> (f32, f32) {
        let (v, p) = self.mix_for(i.owner);
        match self.audio.mixes.get(&i.id) {
            Some((iv, ip)) => ((v as f64 * iv).max(0.0) as f32, (p as f64 + ip).clamp(-1.0, 1.0) as f32),
            None => (v, p),
        }
    }

    /// Starts a sound with a volume and pan of its own.
    #[cfg(feature = "avm2")]
    pub(crate) fn play_mixed(&mut self, id: CharacterId, offset_s: f64, loops: u32, mix: (f64, f64)) -> Option<u32> {
        self.audio.mixes.insert(self.audio.next_id, mix);
        let i = self.script_start_sound(id, None, offset_s, loops);
        if i.is_none() {
            self.audio.mixes.remove(&self.audio.next_id);
        }
        i
    }

    #[cfg(feature = "avm2")]
    pub(crate) fn set_instance_mix(&mut self, instance: u32, mix: (f64, f64)) {
        let Some(i) = self.audio.instances.iter().find(|i| i.id == instance) else {
            return;
        };
        self.audio.mixes.insert(instance, mix);
        let (v, p) = self.instance_mix(i);
        if let (Some(b), Some(id)) = (i.backend, self.audio.backend.as_mut()) {
            id.set_volume_pan(b, v, p);
        }
    }

    fn start_instance(&mut self, key: Key, owner: Option<NodeId>, mut opts: StartOpts, len_ms: f64) -> u32 {
        let id = self.audio.next_id;
        self.audio.next_id = self.audio.next_id.wrapping_add(1).max(1);
        let (mut v, mut p) = self.mix_for(owner);
        if let Some((iv, ip)) = self.audio.mixes.get(&id) {
            v = (v as f64 * iv).max(0.0) as f32;
            p = (p as f64 + ip).clamp(-1.0, 1.0) as f32;
        }
        opts.volume = v;
        opts.pan = p;
        let end = opts.out_ms.unwrap_or(len_ms).min(len_ms);
        let pass_ms = (end - opts.in_ms).max(0.0);
        let backend = match self.handle(key) {
            Some(h) => self.audio.backend.as_mut().map(|b| b.start(h, &opts)),
            None => None,
        };
        self.audio.instances.push(Instance {
            id,
            key,
            owner,
            backend,
            start_ms: self.clock_ms,
            in_ms: opts.in_ms,
            pass_ms,
            loops: opts.loops.max(1),
        });
        id
    }

    /// Starts event sound `id` for `owner`.
    pub(crate) fn start_event_sound(&mut self, id: CharacterId, owner: Option<NodeId>, info: &SoundInfo) -> Option<u32> {
        let def = self.sound_def(id)?;
        let key = Key::Event(id);
        if info.stop {
            self.stop_sounds(|i| i.key == key);
            return None;
        }
        if info.no_multiple && self.audio.instances.iter().any(|i| i.key == key) {
            return None;
        }
        let opts = StartOpts {
            in_ms: info.in_point.map(samples44_ms).unwrap_or(0.0),
            out_ms: info.out_point.map(samples44_ms),
            loops: info.loops.map(|l| l as u32).unwrap_or(1).max(1),
            envelope: info
                .envelope
                .iter()
                .map(|(pos, l, r)| EnvPoint { ms: samples44_ms(*pos), left: *l as f32 / 32768.0, right: *r as f32 / 32768.0 })
                .collect(),
            ..StartOpts::default()
        };
        Some(self.start_instance(key, owner, opts, sound_len_ms(&def)))
    }

    /// Sound.start: `offset_s` in, `loops` passes.
    pub(crate) fn script_start_sound(&mut self, id: CharacterId, owner: Option<NodeId>, offset_s: f64, loops: u32) -> Option<u32> {
        let def = self.sound_def(id)?;
        let len = sound_len_ms(&def);
        let in_ms = (offset_s * 1000.0).clamp(0.0, len);
        let opts = StartOpts { in_ms, loops: loops.max(1), ..StartOpts::default() };
        Some(self.start_instance(Key::Event(id), owner, opts, len))
    }

    fn stop_sounds(&mut self, mut f: impl FnMut(&Instance) -> bool) {
        let mut stopped = Vec::new();
        self.audio.instances.retain(|i| {
            if f(i) {
                stopped.push(i.backend);
                false
            } else {
                true
            }
        });
        if let Some(b) = self.audio.backend.as_mut() {
            for id in stopped.into_iter().flatten() {
                b.stop(id);
            }
        }
    }

    /// Sound.stop: one instance, every instance of a sound, or everything a
    /// clip owns (all sounds for no owner).
    pub(crate) fn script_stop_sound(&mut self, instance: Option<u32>, sound: Option<CharacterId>, owner: Option<NodeId>) {
        if let Some(inst) = instance {
            self.stop_sounds(|i| i.id == inst);
        } else if let Some(s) = sound {
            self.stop_sounds(|i| i.key == Key::Event(s));
        } else if let Some(o) = owner {
            self.stop_sounds(|i| i.owner == Some(o) && matches!(i.key, Key::Event(_)));
        } else {
            self.stop_all_sounds();
        }
    }

    /// stopAllSounds: events and streams (a stream starts again at its
    /// timeline's next block).
    pub(crate) fn stop_all_sounds(&mut self) {
        self.audio.instances.clear();
        self.audio.streams.clear();
        if let Some(b) = self.audio.backend.as_mut() {
            b.stop_all();
        }
    }

    pub(crate) fn sound_position_ms(&self, instance: u32) -> Option<f64> {
        let i = self.audio.instances.iter().find(|i| i.id == instance)?;
        let t = (self.clock_ms - i.start_ms).max(0.0);
        let into = if i.pass_ms > 0.0 { t % i.pass_ms } else { 0.0 };
        Some(i.in_ms + into)
    }

    pub(crate) fn sound_duration_ms(&self, id: CharacterId) -> f64 {
        self.sound_def(id).map(|d| sound_len_ms(&d)).unwrap_or(0.0)
    }

    pub(crate) fn sound_transform(&self, owner: Option<NodeId>) -> (f64, f64) {
        match owner {
            Some(o) => self.audio.transforms.get(&o).copied().unwrap_or((100.0, 0.0)),
            None => self.audio.global,
        }
    }

    pub(crate) fn set_sound_transform(&mut self, owner: Option<NodeId>, volume: f64, pan: f64) {
        let v = if volume.is_finite() { volume } else { 0.0 };
        let p = if pan.is_finite() { pan } else { 0.0 };
        match owner {
            Some(o) if o != self.tree.root() => {
                self.audio.transforms.insert(o, (v, p));
            }
            _ => self.audio.global = (v, p),
        }
        let mixes: Vec<(InstanceId, (f32, f32))> =
            self.audio.instances.iter().filter_map(|i| Some((i.backend?, self.instance_mix(i)))).collect();
        if let Some(b) = self.audio.backend.as_mut() {
            for (id, (v, p)) in mixes {
                b.set_volume_pan(id, v, p);
            }
        }
    }

    pub(crate) fn take_finished_sounds(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.audio.finished)
    }

    /// After a frame: the sounds its timelines asked for, streams whose
    /// clips stopped or left, and instances that ran out.
    pub(crate) fn update_audio(&mut self) {
        if self.audio.backend.is_some() && !self.audio.preload.is_empty() {
            // Sounds decode ahead of their first play a few at a time: with
            // a clock, for up to PRELOAD_MS a frame (at least one sound), so
            // a game with minutes of sound keeps its frame rate as it starts.
            let clock = self.config.wall_clock;
            let start = clock.map(|c| c());
            let mut n = 0;
            while let Some(id) = self.audio.preload.front().copied() {
                let spent = clock.zip(start).map(|(c, t)| c() - t);
                if n > 0 && spent.map_or(n >= 8, |ms| ms >= PRELOAD_MS) {
                    break;
                }
                self.audio.preload.pop_front();
                self.handle(Key::Event(id));
                n += 1;
            }
        }
        for cmd in std::mem::take(&mut self.audio.cmds) {
            match cmd {
                SoundCmd::Event { node, id, info } => {
                    self.start_event_sound(id, Some(node), &info);
                }
                SoundCmd::Stream { node, sprite, frame } => self.stream_frame(node, sprite, frame),
            }
        }
        // Streams follow their clips: a stopped, removed or moved-away clip
        // silences its stream.
        let list: Vec<(NodeId, StreamPlay)> = self.audio.streams.iter().map(|(n, s)| (*n, *s)).collect();
        for (node, s) in list {
            let keep = match self.tree.get(node).filter(|n| !n.script.removed).map(|n| n.kind) {
                Some(NodeKind::Clip(st)) => st.playing && st.sprite == s.sprite && st.frame == s.last_frame,
                _ => false,
            };
            if !keep {
                self.audio.streams.remove(&node);
                let inst = s.instance;
                self.stop_sounds(|i| i.id == inst);
            }
        }
        let now = self.clock_ms;
        let mut done = Vec::new();
        self.audio.instances.retain(|i| {
            if now >= i.end_ms() {
                if matches!(i.key, Key::Event(_)) {
                    done.push(i.id);
                }
                false
            } else {
                true
            }
        });
        self.audio.finished.extend(done);
    }

    /// A clip is on `frame`, which has a block of its timeline's stream:
    /// keep the stream going if it reached this frame in order, else
    /// (re)start it at the block's place.
    fn stream_frame(&mut self, node: NodeId, sprite: CharacterId, frame: u16) {
        if let Some(s) = self.audio.streams.get_mut(&node) {
            let live = self.audio.instances.iter().any(|i| i.id == s.instance);
            if live && s.sprite == sprite && frame == s.last_frame.wrapping_add(1) {
                s.last_frame = frame;
                return;
            }
            let inst = s.instance;
            self.audio.streams.remove(&node);
            self.stop_sounds(|i| i.id == inst);
        }
        let Some(a) = self.stream_for(sprite) else {
            return;
        };
        let Some(at) = a.start_of(frame) else {
            return;
        };
        if at >= a.len_ms {
            return;
        }
        let opts = StartOpts { in_ms: at, ..StartOpts::default() };
        let id = self.start_instance(Key::Stream(sprite), Some(node), opts, a.len_ms);
        self.audio.streams.insert(node, StreamPlay { instance: id, sprite, last_frame: frame });
    }

    /// A button changed state: its DefineButtonSound sound for the
    /// transition (0 over→up, 1 up→over, 2 over→down, 3 down→over).
    pub(crate) fn button_sound(&mut self, node: NodeId, button: CharacterId, from: u8, to: u8) {
        use crate::display::{BUTTON_DOWN, BUTTON_OVER, BUTTON_UP};
        let slot = match (from, to) {
            (BUTTON_OVER, BUTTON_UP) | (BUTTON_DOWN, BUTTON_UP) => 0,
            (BUTTON_UP, BUTTON_OVER) => 1,
            (BUTTON_OVER, BUTTON_DOWN) | (BUTTON_UP, BUTTON_DOWN) => 2,
            (BUTTON_DOWN, BUTTON_OVER) => 3,
            _ => return,
        };
        let s = match self.library.get(button) {
            Some(Character::Button(b)) => b.sounds[slot].clone(),
            _ => None,
        };
        if let Some((id, info)) = s {
            if id != 0 {
                self.start_event_sound(crate::library::sibling(button, id), Some(node), &info);
            }
        }
    }
}

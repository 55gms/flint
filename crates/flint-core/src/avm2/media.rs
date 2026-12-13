//! flash.media: sounds and their channels.

use flint_avm2::builtins::byte_array;
use flint_avm2::object::HostData;
use flint_avm2::{Cx, NativeData, ObjRef, Pack, Res, Value};
use std::rc::Rc;

use super::{events, geom, pl, st};
use crate::library::{Character, CharacterId, SoundDef};

const U: Res<Value> = Ok(Value::Undefined);

/// What a Sound object plays.
#[derive(Default)]
struct SoundData {
    id: Option<CharacterId>,
    url: Option<String>,
    loaded: u32,
    total: i32,
    /// `play` before the file came: the channel and its arguments.
    waiting: Vec<(ObjRef, f64, u32)>,
}

impl HostData for SoundData {
    fn trace(&self, out: &mut Vec<ObjRef>) {
        out.extend(self.waiting.iter().map(|w| w.0));
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A SoundChannel: the instance playing, its volume and pan.
struct Channel {
    instance: u32,
    volume: f64,
    pan: f64,
    /// Where it was when it stopped.
    last: f64,
}

impl HostData for Channel {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[derive(Default)]
pub struct Media {
    /// Channels whose sounds are playing.
    playing: Vec<(u32, ObjRef)>,
    /// Numbers for sounds loaded from files.
    next: u32,
}

impl Media {
    pub fn trace(&self, out: &mut Vec<ObjRef>) {
        out.extend(self.playing.iter().map(|p| p.1));
    }
}

/// Characters of sounds that are no SWF's.
const LOADED: CharacterId = 0xFFFE_0000;

fn host<'a, T: 'static>(cx: &'a mut Cx, t: &Value) -> Option<&'a mut T> {
    match &mut cx.avm.heap.get_mut(t.obj()?).native {
        NativeData::Host(h) => h.as_any_mut().downcast_mut(),
        _ => None,
    }
}

/// Volume and pan (1 = 100%) of a SoundTransform.
pub fn read_transform(cx: &Cx, v: &Value) -> Option<(f64, f64)> {
    (matches!(v, Value::Obj(_)) && cx.is(v, "SoundTransform")).then(|| (cx.slot_num(v, 4), cx.slot_num(v, 5)))
}

pub fn transform(cx: &mut Cx, volume: f64, pan: f64) -> Res<Value> {
    cx.make("SoundTransform", &[volume.into(), pan.into()])
}

/// The channels whose sounds have ended get `soundComplete`.
pub fn run_complete(cx: &mut Cx) {
    let done = pl(cx).take_finished_sounds();
    for id in done {
        let m = &mut st(cx).media;
        let Some(i) = m.playing.iter().position(|p| p.0 == id) else {
            continue;
        };
        let (_, o) = m.playing.swap_remove(i);
        pl(cx).audio.forget(id);
        events::fire(cx, &Value::Obj(o), "Event", "soundComplete", &[]);
    }
}

fn start(cx: &mut Cx, id: CharacterId, ch: &Value, offset: f64, loops: u32) -> bool {
    let Some(c) = host::<Channel>(cx, ch) else {
        return false;
    };
    let mix = (c.volume, c.pan);
    let Some(i) = pl(cx).play_mixed(id, offset / 1000.0, loops, mix) else {
        return false;
    };
    if let Some(c) = host::<Channel>(cx, ch) {
        c.instance = i;
    }
    if let Some(o) = ch.obj() {
        st(cx).media.playing.push((i, o));
    }
    true
}

/// A Sound's file came in (an MP3), or did not.
pub fn loaded(cx: &mut Cx, sound: &Value, data: Result<Vec<u8>, String>) {
    let bytes = match data {
        Ok(b) => b,
        Err(e) => {
            let m = format!("Error #2032: Stream Error. URL: {e}");
            events::fire(cx, sound, "IOErrorEvent", "ioError", &[false.into(), false.into(), m.into(), 2032.into()]);
            return;
        }
    };
    let n = bytes.len() as u32;
    set_bytes(cx, sound, bytes);
    let a = [false.into(), false.into(), (n as f64).into(), (n as f64).into()];
    events::fire(cx, sound, "Event", "open", &[]);
    events::fire(cx, sound, "ProgressEvent", "progress", &a);
    events::fire(cx, sound, "Event", "complete", &[]);
}

/// Files an MP3 as a sound character.
fn set_bytes(cx: &mut Cx, sound: &Value, bytes: Vec<u8>) {
    let n = bytes.len() as u32;
    let Some(m) = flint_audio::mp3_info(&bytes) else {
        return;
    };
    let s = &mut st(cx).media;
    s.next += 1;
    let id = LOADED | s.next & 0xFFFF;
    // As DefineSound has it: the samples to skip come before the frames.
    let mut data = vec![0, 0];
    data.extend_from_slice(&bytes[m.start..]);
    let rate = match m.rate {
        44100 | 48000 | 32000 => 3,
        22050 | 24000 | 16000 => 2,
        11025 | 12000 | 8000 => 1,
        _ => 0,
    };
    let def = SoundDef { id, format: 2, rate, is_16bit: true, stereo: m.stereo, sample_count: m.samples, data: Rc::from(data) };
    pl(cx).library.insert(id, Character::Sound(Rc::new(def)));
    let mut waiting = Vec::new();
    if let Some(d) = host::<SoundData>(cx, sound) {
        d.id = Some(id);
        d.loaded = n;
        d.total = n as i32;
        waiting = std::mem::take(&mut d.waiting);
    }
    for (c, offset, loops) in waiting {
        start(cx, id, &Value::Obj(c), offset, loops);
    }
}

fn load(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let Some(r @ Value::Obj(_)) = a.first() else {
        return U;
    };
    let url = cx.get_public(r, "url")?;
    let url = cx.to_str(&url)?.to_string();
    if let Some(d) = host::<SoundData>(cx, t) {
        d.url = Some(url);
    }
    super::net::request(cx, r, super::net::Kind::Sound(t.obj().unwrap()))?;
    U
}

pub const PACK: Pack = Pack {
    decls: "",
    fns: &[
        ("Sound", |cx, t, a| load(cx, t, a)),
        ("Sound.load", load),
        ("Sound.play", |cx, t, a| {
            let offset = cx.num(a, 0, 0.0)?;
            let loops = cx.int(a, 1, 0)?.max(1) as u32;
            let mix = a.get(2).and_then(|v| read_transform(cx, v)).unwrap_or((1.0, 0.0));
            if st(cx).media.playing.len() >= 32 {
                return Ok(Value::Null);
            }
            let Some(id) = host::<SoundData>(cx, t).map(|d| (d.id, d.url.is_some())) else {
                return Ok(Value::Null);
            };
            let c = cx.avm.native_class("SoundChannel");
            let ch = cx.allocate(c)?;
            if let Some(c) = host::<Channel>(cx, &ch) {
                (c.volume, c.pan) = mix;
            }
            match id {
                (Some(id), _) => {
                    if !start(cx, id, &ch, offset, loops) {
                        return Ok(Value::Null);
                    }
                }
                (None, true) => {
                    let o = ch.obj().unwrap();
                    if let Some(d) = host::<SoundData>(cx, t) {
                        d.waiting.push((o, offset, loops));
                    }
                }
                _ => return Ok(Value::Null),
            }
            Ok(ch)
        }),
        ("Sound.length", |cx, t, _| {
            let id = host::<SoundData>(cx, t).and_then(|d| d.id);
            Ok(id.map_or(0.0, |i| pl(cx).sound_duration_ms(i)).into())
        }),
        ("Sound.bytesLoaded", |cx, t, _| Ok(Value::Uint(host::<SoundData>(cx, t).map_or(0, |d| d.loaded)))),
        ("Sound.bytesTotal", |cx, t, _| Ok(host::<SoundData>(cx, t).map_or(0, |d| d.total).into())),
        ("Sound.url", |cx, t, _| Ok(host::<SoundData>(cx, t).and_then(|d| d.url.clone()).map_or(Value::Null, Value::from))),
        ("Sound.loadCompressedDataFromByteArray", |cx, t, a| {
            let n = cx.uint(a, 1, 0)? as usize;
            if let Some(b) = a.first() {
                let b = byte_array::ba(cx, b)?.read(n).map(|b| b.to_vec());
                if let Some(b) = b {
                    set_bytes(cx, t, b);
                }
            }
            U
        }),
        ("Sound.close", |cx, t, _| {
            if let Some(d) = host::<SoundData>(cx, t) {
                d.waiting.clear();
            }
            U
        }),
        ("SoundChannel.stop", |cx, t, _| {
            let Some(i) = host::<Channel>(cx, t).map(|c| c.instance) else {
                return U;
            };
            let at = pl(cx).sound_position_ms(i);
            if let (Some(c), Some(at)) = (host::<Channel>(cx, t), at) {
                c.last = at;
            }
            pl(cx).script_stop_sound(Some(i), None, None);
            pl(cx).audio.forget(i);
            st(cx).media.playing.retain(|p| p.0 != i);
            U
        }),
        ("SoundChannel.position", |cx, t, _| {
            let Some((i, last)) = host::<Channel>(cx, t).map(|c| (c.instance, c.last)) else {
                return Ok(0.0.into());
            };
            let at = pl(cx).sound_position_ms(i);
            if let (Some(c), Some(at)) = (host::<Channel>(cx, t), at) {
                c.last = at;
            }
            Ok(at.unwrap_or(last).into())
        }),
        ("SoundChannel.soundTransform", |cx, t, _| {
            let (v, p) = host::<Channel>(cx, t).map_or((1.0, 0.0), |c| (c.volume, c.pan));
            transform(cx, v, p)
        }),
        ("SoundChannel.soundTransform=", |cx, t, a| {
            let Some((v, p)) = a.first().and_then(|v| read_transform(cx, v)) else {
                return U;
            };
            let Some(c) = host::<Channel>(cx, t) else {
                return U;
            };
            (c.volume, c.pan) = (v, p);
            let i = c.instance;
            pl(cx).set_instance_mix(i, (v, p));
            U
        }),
        ("SoundChannel.leftPeak", |_, _, _| Ok(0.0.into())),
        ("SoundMixer.soundTransform", |cx, _, _| {
            let (v, p) = pl(cx).sound_transform(None);
            transform(cx, v / 100.0, p / 100.0)
        }),
        ("SoundMixer.soundTransform=", |cx, _, a| {
            if let Some((v, p)) = a.first().and_then(|v| read_transform(cx, v)) {
                pl(cx).set_sound_transform(None, v * 100.0, p * 100.0);
            }
            U
        }),
        ("SoundMixer.stopAll", |cx, _, _| {
            pl(cx).stop_all_sounds();
            st(cx).media.playing.clear();
            U
        }),
        ("SoundMixer.areSoundsInaccessible", |_, _, _| Ok(false.into())),
        ("SoundTransform", |cx, t, a| {
            let (v, p) = (cx.num(a, 0, 1.0)?, cx.num(a, 1, 0.0)?);
            for (i, x) in [1.0, 0.0, 0.0, 1.0, v, p].into_iter().enumerate() {
                cx.set_slot(t, i, x.into());
            }
            U
        }),
        ("SoundLoaderContext", geom::fill),
    ],
    allocs: &[
        ("Sound", |cx, c| {
            let supers = cx.avm.class(c).supers.clone();
            let id = supers.iter().rev().find_map(|s| st(cx).symbols.get(s).copied());
            let n = id.and_then(|i| match pl(cx).library.get(i) {
                Some(Character::Sound(s)) => Some(s.data.len() as u32),
                _ => None,
            });
            let n = n.unwrap_or(0);
            Ok(NativeData::Host(Box::new(SoundData { id, loaded: n, total: n as i32, ..SoundData::default() })))
        }),
        ("SoundChannel", |_, _| Ok(NativeData::Host(Box::new(Channel { instance: 0, volume: 1.0, pan: 0.0, last: 0.0 })))),
    ],
};

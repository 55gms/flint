//! Sound: attachSound, start, stop, volume, pan and transforms for a
//! target clip (or every sound), position, duration and onSoundComplete.

use crate::builtins::{arg, global, num, object_with, opt_str};
use crate::object::{Kind, Native};
use crate::value::Value;
use crate::{Avm1, Avm1Host, DisplayId, Res, SoundStart, SwfId};

struct State {
    clip: Option<DisplayId>,
    sound: Option<(SwfId, u16)>,
    instance: Option<u32>,
}

fn state(avm: &Avm1, this: &Value) -> Option<State> {
    match avm.native(this) {
        Some(Native::Sound { clip, sound, instance, .. }) => Some(State { clip: *clip, sound: *sound, instance: *instance }),
        _ => None,
    }
}

fn construct(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let clip = match arg(args, 0) {
        Value::Undefined | Value::Null => None,
        v => avm.target_value(h, &v)?,
    };
    if let Value::Object(o) = this {
        avm.heap.get_mut(o).kind = Kind::Native(Box::new(Native::Sound {
            clip,
            sound: None,
            volume: 100.0,
            pan: 0.0,
            instance: None,
            position: 0.0,
        }));
    }
    Ok(this)
}

fn attach_sound(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let Some(name) = opt_str(avm, h, args, 0)? else {
        return Ok(Value::Undefined);
    };
    let found = h.sound_lookup(st.clip, &name);
    if let Some(Native::Sound { sound, .. }) = avm.native_mut(&this) {
        if found.is_some() {
            *sound = found;
        }
    }
    Ok(Value::Undefined)
}

fn start(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let Some(sound) = st.sound else {
        return Ok(Value::Undefined);
    };
    let offset = num(avm, h, args, 0)?;
    let loops = num(avm, h, args, 1)?;
    let offset_s = if offset.is_finite() { offset.max(0.0) } else { 0.0 };
    let loops = if loops.is_finite() && loops >= 1.0 { loops.min(u32::MAX as f64) as u32 } else { 1 };
    let inst = h.sound_start(SoundStart { owner: st.clip, sound, offset_s, loops });
    if let Some(Native::Sound { instance, .. }) = avm.native_mut(&this) {
        *instance = inst;
    }
    if let (Some(i), Value::Object(o)) = (inst, &this) {
        avm.sounds.insert(i, *o);
    }
    Ok(Value::Undefined)
}

fn stop(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    match opt_str(avm, h, args, 0)? {
        Some(name) => {
            if let Some(s) = h.sound_lookup(st.clip, &name) {
                h.sound_stop(None, Some(s), None);
            }
        }
        None => {
            h.sound_stop(None, None, st.clip);
            if st.clip.is_none() {
                avm.sounds.clear();
            }
        }
    }
    if let Value::Object(o) = this {
        avm.sounds.retain(|_, v| *v != o);
    }
    Ok(Value::Undefined)
}

fn get_volume(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    Ok(Value::Number(h.sound_transform(st.clip).0))
}

fn set_volume(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let v = num(avm, h, args, 0)?;
    let (_, pan) = h.sound_transform(st.clip);
    h.set_sound_transform(st.clip, if v.is_nan() { 0.0 } else { v }, pan);
    Ok(Value::Undefined)
}

fn get_pan(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    Ok(Value::Number(h.sound_transform(st.clip).1))
}

fn set_pan(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let p = num(avm, h, args, 0)?;
    let (vol, _) = h.sound_transform(st.clip);
    h.set_sound_transform(st.clip, vol, if p.is_nan() { 0.0 } else { p });
    Ok(Value::Undefined)
}

/// getTransform: the pan as a left/right matrix (ll, lr, rr, rl in %).
fn get_transform(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let (_, pan) = h.sound_transform(st.clip);
    let ll = if pan > 0.0 { 100.0 - pan } else { 100.0 };
    let rr = if pan < 0.0 { 100.0 + pan } else { 100.0 };
    object_with(avm, h, &[("ll", ll), ("lr", 0.0), ("rr", rr), ("rl", 0.0)])
}

/// setTransform: the left/right levels become a pan (cross-channel mixing
/// is not modelled).
fn set_transform(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let Value::Object(src) = arg(args, 0) else {
        return Ok(Value::Undefined);
    };
    let level = |avm: &mut Avm1, h: &mut dyn Avm1Host, k: &str, d: f64| -> Res<f64> {
        let a = avm.intern(k);
        if !avm.has_property(h, src, a) {
            return Ok(d);
        }
        let v = avm.get(h, src, a)?;
        let n = avm.to_number(h, &v)?;
        Ok(if n.is_finite() { n } else { d })
    };
    let ll = level(avm, h, "ll", 100.0)?;
    let rr = level(avm, h, "rr", 100.0)?;
    let lr = level(avm, h, "lr", 0.0)?;
    let rl = level(avm, h, "rl", 0.0)?;
    let left = ll + rl;
    let right = rr + lr;
    let pan = if left + right > 0.0 { (right - left) / left.max(right) * 100.0 } else { 0.0 };
    let (vol, _) = h.sound_transform(st.clip);
    h.set_sound_transform(st.clip, vol, pan.clamp(-100.0, 100.0));
    Ok(Value::Undefined)
}

fn position(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    let pos = match st.instance.and_then(|i| h.sound_position(i)) {
        Some(p) => {
            if let Some(Native::Sound { position, .. }) = avm.native_mut(&this) {
                *position = p;
            }
            p
        }
        // A finished or stopped sound keeps its last position.
        None => match avm.native(&this) {
            Some(Native::Sound { position, .. }) => *position,
            _ => 0.0,
        },
    };
    Ok(Value::Number(pos.round()))
}

fn duration(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    let Some(st) = state(avm, &this) else {
        return Ok(Value::Undefined);
    };
    match st.sound {
        Some(s) => Ok(Value::Number(h.sound_duration(s).round())),
        None => Ok(Value::Undefined),
    }
}

fn get_bytes(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    match state(avm, &this) {
        Some(State { sound: Some(_), .. }) => Ok(Value::Number(1.0)),
        _ => Ok(Value::Undefined),
    }
}

/// loadSound: external MP3s are not fetched (none in the corpus); the
/// host is told, and onLoad(false) is queued.
fn load_sound(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let url = opt_str(avm, h, args, 0)?.unwrap_or_default();
    let streaming = arg(args, 1).as_bool(avm.version);
    if let Value::Object(o) = this {
        h.load_sound(o, &url, streaming);
        let name = avm.intern("onLoad");
        let f = avm.get(h, o, name)?;
        if matches!(f, Value::Object(_)) {
            avm.queue.push_back(crate::Queued::Call { f, this: this.clone(), args: vec![Value::Bool(false)] });
        }
    }
    Ok(Value::Undefined)
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.sound;
    let c = avm.new_class(construct, Some(construct), p);
    avm.define_fn(p, "attachSound", attach_sound);
    avm.define_fn(p, "start", start);
    avm.define_fn(p, "stop", stop);
    avm.define_fn(p, "getVolume", get_volume);
    avm.define_fn(p, "setVolume", set_volume);
    avm.define_fn(p, "getPan", get_pan);
    avm.define_fn(p, "setPan", set_pan);
    avm.define_fn(p, "getTransform", get_transform);
    avm.define_fn(p, "setTransform", set_transform);
    avm.define_fn(p, "loadSound", load_sound);
    avm.define_fn(p, "getBytesLoaded", get_bytes);
    avm.define_fn(p, "getBytesTotal", get_bytes);
    avm.define_accessor(p, "position", position, None);
    avm.define_accessor(p, "duration", duration, None);
    global(avm, "Sound", Value::Object(c));
}

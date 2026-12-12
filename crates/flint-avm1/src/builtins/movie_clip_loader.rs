//! MovieClipLoader: loadClip, unloadClip, getProgress and the listener
//! events (the loader is its own first listener).

use crate::builtins::as_broadcaster::make_broadcaster;
use crate::builtins::{arg, global, object_with, opt_str};
use crate::value::Value;
use crate::{Avm1, Avm1Host, LoadKind, LoadTarget, Res};

fn construct(avm: &mut Avm1, _: &mut dyn Avm1Host, this: Value, _: &[Value]) -> Res<Value> {
    if let Value::Object(o) = this {
        make_broadcaster(avm, o);
        if let Some(Value::Object(l)) = avm.get_own(o, "_listeners") {
            if let crate::object::Kind::Array(v) = &mut avm.heap.get_mut(l).kind {
                v.push(this.clone());
            }
        }
    }
    Ok(this)
}

/// A target argument: a clip, a path, or a level number.
fn target(avm: &mut Avm1, h: &mut dyn Avm1Host, v: &Value) -> Res<Option<LoadTarget>> {
    Ok(match v {
        Value::Number(n) => Some(LoadTarget::Level(*n as i32)),
        Value::Undefined | Value::Null => None,
        v => avm.target_value(h, v)?.map(LoadTarget::Clip),
    })
}

fn load_clip(avm: &mut Avm1, h: &mut dyn Avm1Host, this: Value, args: &[Value]) -> Res<Value> {
    let (Some(url), Value::Object(me)) = (opt_str(avm, h, args, 0)?, this) else {
        return Ok(Value::Bool(false));
    };
    let Some(t) = target(avm, h, &arg(args, 1))? else {
        return Ok(Value::Bool(false));
    };
    avm.loaders.push(me);
    h.load_url(&url, "GET", None, LoadKind::Movie { target: t, loader: Some(me) });
    Ok(Value::Bool(true))
}

fn unload_clip(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    match target(avm, h, &arg(args, 0))? {
        Some(t) => {
            h.unload_movie(t);
            Ok(Value::Bool(true))
        }
        None => Ok(Value::Bool(false)),
    }
}

fn get_progress(avm: &mut Avm1, h: &mut dyn Avm1Host, _: Value, args: &[Value]) -> Res<Value> {
    let Some(t) = target(avm, h, &arg(args, 0))? else {
        return Ok(Value::Undefined);
    };
    let (loaded, total) = match h.load_progress(t) {
        Some(p) => p,
        None => match t {
            LoadTarget::Clip(d) => h.bytes_loaded(d),
            LoadTarget::Level(n) => h.level(n).map(|d| h.bytes_loaded(d)).unwrap_or((0.0, 0.0)),
        },
    };
    object_with(avm, h, &[("bytesLoaded", loaded), ("bytesTotal", total)])
}

pub fn init(avm: &mut Avm1) {
    let p = avm.protos.clip_loader;
    let c = avm.new_class(construct, Some(construct), p);
    avm.define_fn(p, "loadClip", load_clip);
    avm.define_fn(p, "unloadClip", unload_clip);
    avm.define_fn(p, "getProgress", get_progress);
    global(avm, "MovieClipLoader", Value::Object(c));
}

//! SharedObject files use the Ruffle storage key and a TCSO envelope.
use super::{pl, report, st};
use crate::Player;
use flint_avm1::builtins::shared_object::{base64_decode, base64_encode, shared_object_key};
use flint_avm2::builtins::{amf, object};
use flint_avm2::{Cx, Pack, Res, Value};

fn decode(cx: &mut Cx, bytes: &[u8]) -> Option<(Value, u32)> {
    let mut r = amf::Reader::new(bytes);
    if r.u16()? != 0xbf || r.u32()? as usize != bytes.len() - 6 || r.take(10)? != b"TCSO\0\x04\0\0\0\0" {
        return None;
    }
    r.utf()?;
    let version = r.u32()?;
    if !matches!(version, 0 | 3) {
        return None;
    }
    let o = cx.avm.new_object();
    while r.pos < bytes.len() {
        let name = if version == 3 { r.str3()? } else { r.utf()? };
        let value = r.value(cx, version == 3)?;
        r.u8()?;
        cx.avm.set_dynamic(o, &name.to_string(), value);
    }
    Some((o.into(), version))
}
fn encode(cx: &mut Cx, t: &Value, key: &str) -> Res<Vec<u8>> {
    let mut w = amf::Writer::default();
    let Some(o) = cx.slot(t, 1).obj() else { return Ok(vec![]) };
    let version = cx.slot_num(t, 2) as u32;
    let entries = object::keys(cx, o);
    if entries.is_empty() {
        return Ok(vec![]);
    }
    w.out.extend(b"\0\xbf\0\0\0\0TCSO\0\x04\0\0\0\0");
    let name = key.rsplit('/').next().unwrap_or_default();
    fn utf(out: &mut Vec<u8>, s: &str) {
        let len = s.len().min(65535);
        out.extend((len as u16).to_be_bytes());
        out.extend(&s.as_bytes()[..len]);
    }
    utf(&mut w.out, name);
    w.out.extend(version.to_be_bytes());
    for (k, v) in entries {
        if version == 3 {
            w.str3(&k)
        } else {
            utf(&mut w.out, &k.to_string())
        }
        w.value(cx, &v, version == 3)?;
        w.out.push(0);
    }
    let len = (w.out.len() - 6) as u32;
    w.out[2..6].copy_from_slice(&len.to_be_bytes());
    Ok(w.out)
}
fn key(cx: &mut Cx, t: &Value) -> Option<String> {
    st(cx)
        .net
        .shared
        .iter()
        .find(|(_, o)| Some(**o) == t.obj())
        .map(|(k, _)| k.clone())
}
fn write(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    store(cx, t, true)
}
// Only the game's own flush removes a save whose data is empty: the flush on
// page hide must not wipe a save that could not be read.
fn store(cx: &mut Cx, t: &Value, may_remove: bool) -> Res<Value> {
    if let Some(k) = key(cx, t) {
        let b = encode(cx, t, &k)?;
        let storage = &mut pl(cx).config.storage;
        if b.is_empty() {
            if may_remove {
                storage.remove(&k)
            }
        } else if !storage.set(&k, &base64_encode(&b)) {
            return Err(cx.error("Error", 2130, "Unable to flush SharedObject."));
        }
    }
    Ok("flushed".into())
}
pub(crate) fn flush(p: &mut Player) {
    super::legacy::each(p, Player::flush_shared_objects);
    p.with_vm(|cx| {
        let objs = st(cx).net.shared.values().copied().collect::<Vec<_>>();
        for o in objs {
            if let Err(e) = store(cx, &o.into(), false) {
                report(cx, &e);
            }
        }
    });
}
pub const PACK: Pack = Pack {
    decls: "",
    allocs: &[],
    fns: &[
        ("SharedObject.getLocal", |cx, _, a| {
            let name = cx.string(a, 0, "")?.to_string();
            let path = if let Some(v) = a.get(1).filter(|v| !v.is_nullish()) {
                Some(cx.to_str(v)?.to_string())
            } else {
                None
            };
            let secure = cx.boolean(a, 2, false);
            let Some(k) = shared_object_key(&pl(cx).shown_url(), &name, path.as_deref(), secure) else {
                return Err(cx.error("Error", 2130, "Unable to get SharedObject."));
            };
            if let Some(o) = st(cx).net.shared.get(&k) {
                return Ok((*o).into());
            }
            let t = cx.make("SharedObject", &[])?;
            let stored = pl(cx).config.storage.get(&k);
            let (data, version) = stored
                .as_deref()
                .and_then(base64_decode)
                .and_then(|b| decode(cx, &b))
                .unwrap_or_else(|| (cx.avm.new_object().into(), 3));
            cx.set_slot(&t, 1, data);
            cx.set_slot(&t, 2, version.into());
            st(cx).net.shared.insert(k, t.obj().unwrap());
            Ok(t)
        }),
        ("SharedObject.data", |cx, t, _| Ok(cx.slot(t, 1))),
        ("SharedObject.objectEncoding", |cx, t, _| Ok(cx.slot(t, 2))),
        ("SharedObject.objectEncoding=", |cx, t, a| {
            let v = cx.uint(a, 0, 3)?;
            if matches!(v, 0 | 3) {
                cx.set_slot(t, 2, v.into())
            }
            Ok(Value::Undefined)
        }),
        ("SharedObject.size", |cx, t, _| {
            let k = key(cx, t).unwrap_or_default();
            Ok((encode(cx, t, &k)?.len() as u32).into())
        }),
        ("SharedObject.flush", write),
        ("SharedObject.clear", |cx, t, _| {
            if let Some(o) = cx.slot(t, 1).obj() {
                if let Some(e) = &mut cx.avm.heap.get_mut(o).ext {
                    e.props.clear();
                }
            }
            if let Some(k) = key(cx, t) {
                pl(cx).config.storage.remove(&k);
            }
            Ok(Value::Undefined)
        }),
        ("SharedObject.setProperty", |cx, t, a| {
            let name = cx.string(a, 0, "")?.to_string();
            cx.set_public(&cx.slot(t, 1), &name, a.get(1).cloned().unwrap_or(Value::Null))?;
            Ok(Value::Undefined)
        }),
    ],
};

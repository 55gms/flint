//! flash.net requests and per-movie loader metadata.
use super::{Swf, events, media, pl, st, system};
use crate::{Player, Request};
use flint_avm1::Avm1Host;
use flint_avm2::builtins::{byte_array, object};
use flint_avm2::{Cx, ObjRef, Pack, Res, Value};
use std::collections::HashMap;

const U: Res<Value> = Ok(Value::Undefined);

#[derive(Default)]
pub struct Net {
    pub(super) next: u32,
    pending: HashMap<u32, Kind>,
    /// Coalesce network chunks between ticks, in arrival order.
    chunks: Vec<(u32, Vec<u8>, Option<u32>)>,
    pub done: Vec<(u32, Result<Vec<u8>, String>)>,
    pub shared: HashMap<String, ObjRef>,
}
pub enum Kind {
    Sound(ObjRef),
    Data(ObjRef),
    Movie(ObjRef, usize),
    Send,
}
impl Net {
    pub fn trace(&self, out: &mut Vec<ObjRef>) {
        for k in self.pending.values() {
            if let Kind::Sound(o) | Kind::Data(o) | Kind::Movie(o, _) = k {
                out.push(*o)
            }
        }
        out.extend(self.shared.values().copied());
    }
}

impl Player {
    /// Only AS3 Loader requests consume partial SWF responses.
    pub fn loading_movie(&self, id: u32) -> bool {
        matches!(self.as3.as_ref().and_then(|s| s.net.pending.get(&id)), Some(Kind::Movie(..)))
    }

    /// Queue bytes without invoking scripts from a browser fetch callback.
    /// A false return asks the caller to stop reading a cancelled request.
    pub fn push_movie_bytes(&mut self, id: u32, chunk: &[u8], total: Option<u32>) -> bool {
        if !self.loading_movie(id) {
            return false;
        }
        let net = &mut self.as3.as_mut().expect("AS3 movie").net;
        if let Some((_, buf, _)) = net.chunks.iter_mut().find(|(key, _, _)| *key == id) {
            buf.extend_from_slice(chunk);
        } else {
            net.chunks.push((id, chunk.to_vec(), total));
        }
        true
    }
}

pub fn parse_query(q: &str) -> Vec<(String, String)> {
    fn decode(s: &str) -> String {
        let s = s.replace('+', " ");
        object::uri_decode(&s, "").map_or(s, |b| String::from_utf8_lossy(&b).into_owned())
    }
    q.split('#')
        .next()
        .unwrap_or_default()
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let (k, v) = s.split_once('=').unwrap_or((s, ""));
            (decode(k), decode(v))
        })
        .collect()
}
fn variables(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let Some(v) = a.first().filter(|v| !v.is_nullish()) else {
        return U;
    };
    let query = cx.to_str(v)?.to_string();
    let o = cx.this_obj(t)?;
    for (key, value) in parse_query(&query) {
        let old = cx.get_public(t, &key)?;
        let value = if old.is_nullish() {
            value.into()
        } else if let Some(arr) = old.obj().and_then(|o| flint_avm2::builtins::array::arr_mut(cx, o)) {
            arr.push(value.into());
            continue;
        } else {
            cx.avm.new_array(vec![old, value.into()])
        };
        cx.avm.set_dynamic(o, &key, value);
    }
    U
}
fn query(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let mut pairs = vec![];
    let o = cx.this_obj(t)?;
    for (key, v) in object::keys(cx, o) {
        let k = object::uri_encode(&key.to_string(), "-_.~");
        let values = flint_avm2::builtins::array::arr(cx, &v).cloned().unwrap_or_else(|| vec![v]);
        for value in values {
            let val = object::uri_encode(&cx.to_str(&value)?.to_string(), "-_.~");
            pairs.push(format!("{k}={val}"));
        }
    }
    Ok(pairs.join("&").into())
}
fn request_parts(cx: &mut Cx, r: &Value) -> Res<(String, String, Option<String>)> {
    let url = cx.get_public(r, "url")?;
    let mut url = cx.to_str(&url)?.to_string();
    let method = cx.get_public(r, "method")?;
    let post = cx.to_str(&method)?.to_string().eq_ignore_ascii_case("post");
    let data = cx.get_public(r, "data")?;
    let mut body = None;
    if !data.is_nullish() {
        let s = cx.to_str(&data)?.to_string();
        if post {
            body = Some(s)
        } else if !s.is_empty() {
            url.push(if url.contains('?') { '&' } else { '?' });
            url.push_str(&s)
        }
    }
    Ok((url, if post { "POST" } else { "GET" }.into(), body))
}
pub fn queue(cx: &mut Cx, kind: Kind, bytes: Vec<u8>) {
    let net = &mut st(cx).net;
    net.next = net.next.wrapping_add(1);
    net.pending.insert(net.next, kind);
    net.done.push((net.next, Ok(bytes)));
}
pub fn cancel(cx: &mut Cx, o: ObjRef) {
    st(cx)
        .net
        .pending
        .retain(|_, kind| !matches!(kind,Kind::Movie(loader,_) if *loader==o));
}
pub fn request(cx: &mut Cx, r: &Value, kind: Kind) -> Res<()> {
    let (url, method, body) = request_parts(cx, r)?;
    let net = &mut st(cx).net;
    net.next = net.next.wrapping_add(1);
    let id = net.next;
    net.pending.insert(id, kind);
    pl(cx).requests.push(Request::Load { id, url, method, body });
    Ok(())
}
fn load(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    if let Some(r) = a.first().filter(|v| !v.is_nullish()) {
        let o = cx.this_obj(t)?;
        request(cx, r, Kind::Data(o))?;
    }
    U
}
pub fn io_error(cx: &mut Cx, t: &Value, msg: String) {
    events::fire(
        cx,
        t,
        "IOErrorEvent",
        "ioError",
        &[false.into(), false.into(), msg.into(), 2032.into()],
    );
}
pub fn finish(p: &mut Player) {
    if !p
        .as3
        .as_ref()
        .is_some_and(|s| !s.net.done.is_empty() || !s.net.chunks.is_empty())
    {
        return;
    }
    p.with_vm(|cx| {
        let mut done = std::mem::take(&mut st(cx).net.done);
        for (id, mut bytes, total) in std::mem::take(&mut st(cx).net.chunks) {
            // If the response ended this tick, dispatch a single final progress event.
            if let Some((_, result)) = done.iter_mut().find(|(key, _)| *key == id) {
                if let Ok(last) = result {
                    bytes.append(last);
                    *last = bytes;
                }
                continue;
            }
            let Some(&Kind::Movie(loader, i)) = st(cx).net.pending.get(&id) else {
                continue;
            };
            super::loader::receive(cx, loader, i, Ok(bytes), total, false);
        }
        for (id, result) in done {
            match st(cx).net.pending.remove(&id) {
                Some(Kind::Movie(loader, i)) => super::loader::receive(cx, loader, i, result, None, true),
                Some(Kind::Sound(o)) => media::loaded(cx, &Value::Obj(o), result),
                Some(Kind::Data(o)) => {
                    let t = Value::Obj(o);
                    let bytes = match result {
                        Ok(b) => b,
                        Err(e) => {
                            io_error(cx, &t, e);
                            continue;
                        }
                    };
                    let n = bytes.len() as u32;
                    let format = cx.slot(&t, 2);
                    let value = match cx.to_str(&format).map(|s| s.to_string()).as_deref() {
                        Ok("binary") => byte_array::make(cx, bytes),
                        Ok("variables") => cx
                            .make("URLVariables", &[String::from_utf8_lossy(&bytes).into_owned().into()])
                            .unwrap_or(Value::Null),
                        _ => String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').into(),
                    };
                    events::fire(cx, &t, "Event", "open", &[]);
                    cx.set_slot(&t, 3, n.into());
                    cx.set_slot(&t, 4, n.into());
                    events::fire(
                        cx,
                        &t,
                        "ProgressEvent",
                        "progress",
                        &[false.into(), false.into(), (n as f64).into(), (n as f64).into()],
                    );
                    cx.set_slot(&t, 1, value);
                    events::fire(cx, &t, "Event", "complete", &[]);
                }
                _ => {}
            }
        }
    });
}

pub fn new_info(cx: &mut Cx, id: usize) {
    let info = cx.make("LoaderInfo", &[]).ok().and_then(|v| v.obj());
    st(cx).swfs[id].info = info;
}
// An unloaded Loader keeps its LoaderInfo, but it must not report the
// main movie's size, content, domain or bytes.
fn index(cx: &mut Cx, t: &Value) -> Option<usize> {
    let info = t.obj()?;
    st(cx).swfs.iter().position(|w| w.info == Some(info))
}
fn movie<'a>(cx: &'a mut Cx, t: &Value) -> Option<&'a Swf> {
    let i = index(cx, t)?;
    st(cx).swfs.get(i)
}
fn bytes(cx: &mut Cx, t: &Value) -> Option<Vec<u8>> {
    let i = index(cx, t)?;
    if i == 0 {
        let bytes = pl(cx).decoder.uncompressed_bytes();
        if bytes.is_none() {
            // Player::root_tag let the body go: its first script never names it.
            cx.trace("LoaderInfo.bytes: the main movie's bytes were not kept");
        }
        return bytes;
    }
    // Children keep the smaller original download. Inflate only when
    // requested and never expose a mutable alias of the movie data.
    let w = &st(cx).swfs[i];
    if let Some(stream) = &w.stream {
        return stream.decoder.uncompressed_bytes();
    }
    let data = w.bytes.as_deref()?;
    let mut decoder = flint_swf::StreamDecoder::new();
    decoder.push(data).ok()?;
    decoder.finish().ok()?;
    decoder.uncompressed_bytes()
}
pub const PACK: Pack = Pack {
    decls: "",
    allocs: &[],
    fns: &[
        ("LoaderInfo.uncaughtErrorEvents", |cx, t, _| {
            let errors = cx.slot(t, 2);
            if !errors.is_nullish() {
                return Ok(errors);
            }
            let errors = cx.make("UncaughtErrorEvents", &[])?;
            cx.set_slot(t, 2, errors.clone());
            Ok(errors)
        }),
        ("LoaderInfo.bytesLoaded", |cx, t, _| {
            let Some(i) = index(cx, t) else { return Ok(0u32.into()) };
            if i != 0 {
                return Ok(st(cx).swfs[i].bytes_loaded.into());
            }
            let total = st(cx).swfs[i].bytes_total;
            let p = pl(cx);
            Ok(if !p.complete { total.min(p.bytes_in() as u32) } else { total }.into())
        }),
        ("LoaderInfo.bytesTotal", |cx, t, _| {
            Ok(movie(cx, t).map_or(0, |m| m.bytes_total).into())
        }),
        ("LoaderInfo.width", |cx, t, _| {
            Ok((movie(cx, t).map_or(0., |m| m.size.0) as i32).into())
        }),
        ("LoaderInfo.height", |cx, t, _| {
            Ok((movie(cx, t).map_or(0., |m| m.size.1) as i32).into())
        }),
        ("LoaderInfo.frameRate", |cx, t, _| {
            Ok(movie(cx, t).map_or(0., |m| m.fps).into())
        }),
        ("LoaderInfo.swfVersion", |cx, t, _| {
            Ok((movie(cx, t).map_or(0, |m| m.version) as u32).into())
        }),
        ("LoaderInfo.actionScriptVersion", |cx, t, _| {
            Ok(if movie(cx, t).is_some_and(|m| m.legacy.is_some()) { 2u32 } else { 3u32 }.into())
        }),
        ("LoaderInfo.url", |cx, t, _| {
            Ok(movie(cx, t).map_or_else(String::new, |m| m.url.clone()).into())
        }),
        ("LoaderInfo.loaderURL", |cx, _, _| Ok(st(cx).swfs[0].url.clone().into())),
        ("LoaderInfo.contentType", |_, _, _| Ok("application/x-shockwave-flash".into())),
        ("LoaderInfo.sameDomain", |_, _, _| Ok(true.into())),
        ("LoaderInfo.childAllowsParent", |_, _, _| Ok(true.into())),
        ("LoaderInfo.parentAllowsChild", |_, _, _| Ok(true.into())),
        ("LoaderInfo.content", |cx, t, _| {
            Ok(movie(cx, t).and_then(|m| m.root).and_then(|id| pl(cx).obj(id)).into())
        }),
        ("LoaderInfo.loader", |cx, t, _| Ok(cx.slot(t, 1))),
        ("LoaderInfo.applicationDomain", |cx, t, _| {
            let Some(d) = movie(cx, t).map(|m| m.domain) else {
                return Ok(Value::Null);
            };
            system::domain(cx, d)
        }),
        ("LoaderInfo.bytes", |cx, t, _| {
            let bytes = bytes(cx, t).unwrap_or_default();
            Ok(byte_array::make(cx, bytes))
        }),
        ("LoaderInfo.parameters", |cx, t, _| {
            let o = cx.avm.new_object();
            for (k, v) in movie(cx, t).map(|m| m.params.clone()).unwrap_or_default() {
                cx.avm.set_dynamic(o, &k, v.into());
            }
            Ok(o.into())
        }),
        ("URLVariables", variables),
        ("URLVariables.decode", variables),
        ("URLVariables.toString", query),
        ("URLRequest", |cx, t, a| {
            if let Some(url) = a.first() {
                cx.set_slot(t, 0, url.clone());
            }
            cx.set_slot(t, 1, "GET".into());
            cx.set_slot(t, 3, "application/x-www-form-urlencoded".into());
            let headers = cx.avm.new_array(vec![]);
            cx.set_slot(t, 4, headers);
            U
        }),
        ("URLRequestHeader", |cx, t, a| {
            for (i, v) in a.iter().take(2).enumerate() {
                cx.set_slot(t, i, v.clone());
            }
            U
        }),
        ("URLLoader", load),
        ("URLLoader.load", load),
        ("URLLoader.close", |cx, t, _| {
            st(cx)
                .net
                .pending
                .retain(|_, k| !matches!(k,Kind::Data(o) if Some(*o)==t.obj()));
            U
        }),
        ("sendToURL", |cx, _, a| {
            if let Some(r) = a.first() {
                request(cx, r, Kind::Send)?;
            }
            U
        }),
        ("navigateToURL", |cx, _, a| {
            if let Some(r) = a.first() {
                let (url, _, _) = request_parts(cx, r)?;
                let target = cx.string(a, 1, "_blank")?.to_string();
                Avm1Host::navigate(pl(cx), &url, &target);
            }
            U
        }),
        ("fscommand", |cx, _, a| {
            let cmd = cx.string(a, 0, "")?.to_string();
            let args = cx.string(a, 1, "")?.to_string();
            Avm1Host::fscommand(pl(cx), &cmd, &args);
            U
        }),
    ],
};

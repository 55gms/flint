//! A Loader owns a stable event dispatcher across requests. Each loaded
//! movie has a distinct character space, even when sharing a domain.
use super::{Swf, frame, me, net, node_of, pl, rooted, st, system};
use crate::geom::Bounds;
use crate::library::{Character, SpriteDef};
use crate::timeline::PlaceState;
use flint_avm2::builtins::{byte_array, utils::caller_domain};
use flint_avm2::{ClassId, Cx, NativeData, ObjRef, Pack, Res, Value};
use flint_swf::{StreamDecoder, Tag, parse_tag};
use std::rc::Rc;

const U: Res<Value> = Ok(Value::Undefined);

fn bytes(cx: &mut Cx, class: ClassId) -> Res<NativeData> {
    let mut b = flint_avm2::bytes::ByteArray::default();
    let supers = cx.avm.class(class).supers.clone();
    if let Some(ch) = supers.iter().rev().find_map(|c| st(cx).symbols.get(c).copied()) {
        if let Some(Character::Binary(data)) = pl(cx).library.get(ch) {
            b.data = data.to_vec();
        }
    }
    Ok(NativeData::Bytes(Box::new(b)))
}
fn info(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let id = me(cx, t)?;
    if let Some(o) = pl(cx).a3(id).and_then(|a| a.info) {
        return Ok(o.into());
    }
    let v = cx.make("LoaderInfo", &[])?;
    cx.set_slot(&v, 1, t.clone());
    if let Some(a) = pl(cx).a3m(id) {
        a.info = v.obj();
    }
    Ok(v)
}
fn unload(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let id = me(cx, t)?;
    let o = cx.this_obj(t)?;
    net::cancel(cx, o);
    let child = pl(cx).tree.children(id).next();
    if let Some(c) = child.filter(|c| pl(cx).a3(*c).is_some_and(|a| a.legacy)) {
        super::legacy::flush(pl(cx), c);
    }
    if let Some(c) = child {
        frame::remove_child(cx, c);
    }
    for w in &mut st(cx).swfs {
        if w.loader == Some(o) {
            w.loader = None;
            w.info = None;
            w.bytes = None;
            w.stream = None;
            w.root = None;
            w.legacy = None;
        }
    }
    U
}
fn load(cx: &mut Cx, t: &Value, a: &[Value], from_bytes: bool) -> Res<Value> {
    let Some(r) = a.first().filter(|v| !v.is_nullish()) else {
        return Err(cx.null_param("request"));
    };
    unload(cx, t, &[])?;
    let o = cx.this_obj(t)?;
    let domain = if let Some(context) = a.get(1).filter(|c| cx.is(c, "LoaderContext")) {
        let d = cx.slot(context, 1);
        (!d.is_nullish()).then(|| system::domain_id(cx, &d))
    } else {
        None
    }
    .unwrap_or_else(|| cx.avm.new_domain(Some(caller_domain(cx))));
    let mut w = Swf::new(domain, st(cx).swfs[0].version);
    w.info = info(cx, t, &[])?.obj();
    w.stream = Some(Box::default());
    w.loader = Some(o);
    let i = st(cx).swfs.len();
    if i >= 0xfffe {
        return Err(cx.range_error(1506, "Too many loaded movies."));
    }
    let k = net::Kind::Movie(o, i);
    if from_bytes {
        let data = byte_array::ba(cx, r)?.data.clone();
        w.url = st(cx).swfs[0].url.clone();
        net::queue(cx, k, data);
    } else {
        let url = cx.get_public(r, "url")?;
        w.url = cx.to_str(&url)?.to_string();
        if let Some((_, q)) = w.url.split_once('?') {
            w.params = net::parse_query(q);
        }
        net::request(cx, r, k)?;
    }
    st(cx).swfs.push(w);
    U
}

/// Each movie owns its decoder and JPEG tables even if its ABC shares a domain.
#[derive(Default)]
pub(crate) struct MovieStream {
    pub decoder: StreamDecoder,
    raw: Vec<u8>,
    tables: Option<Rc<[u8]>>,
    opened: bool,
    as3: bool,
    init: crate::frame::InitActions,
}

fn decode(cx: &mut Cx, i: usize, stream: &mut MovieStream, data: Vec<u8>, last: bool) -> Result<bool, String> {
    if stream.raw.is_empty() {
        stream.decoder.retain_body();
    }
    stream.decoder.push(&data).map_err(|e| e.to_string())?;
    if stream.raw.is_empty() {
        stream.raw = data;
    } else {
        stream.raw.extend_from_slice(&data);
    }
    if last {
        stream.decoder.finish().map_err(|e| e.to_string())?;
    }
    let Some(h) = stream.decoder.header() else { return Ok(false) };
    let header = h.clone();
    let version = h.version;
    let base = (i as u32) << 16;
    let size = Bounds::from_swf(&h.stage);
    let w = &mut st(cx).swfs[i];
    w.size = (size.width() as f64 / 20., size.height() as f64 / 20.);
    w.fps = h.frame_rate as f64;
    w.version = version;
    let p = pl(cx);
    let mut sprite = p.library.take_sprite(base).unwrap_or_else(|| {
        Rc::new(SpriteDef {
            id: base,
            frame_count: h.frame_count,
            ..Default::default()
        })
    });
    let root = Rc::make_mut(&mut sprite);
    let old_base = std::mem::replace(&mut p.library.base, base);
    std::mem::swap(&mut p.library.jpeg_tables, &mut stream.tables);
    while let Some(rec) = stream.decoder.next_tag() {
        p.library.begin_tag(&rec);
        let Ok((tag, _)) = parse_tag(&rec, version) else { continue };
        match &tag {
            Tag::End => break,
            Tag::DefineSprite { id, frame_count, tags } => {
                let id = base | *id as u32;
                let s = crate::build_sprite(&mut p.library, id, *frame_count, tags, rec.data_offset() + 4, version);
                p.library.insert(id, Character::Sprite(Rc::new(s)));
                continue;
            }
            Tag::FileAttributes { is_as3, .. } => stream.as3 |= version >= 9 && *is_as3,
            Tag::DoAbc { .. } | Tag::SymbolClass(_) => {
                stream.as3 |= matches!(&tag, Tag::DoAbc { .. });
                super::script_tag(p, i, root.timeline.building_frame(), &tag);
            }
            Tag::DoInitAction { sprite_id, actions } => {
                let block = p.library.add_actions(actions);
                let init = &mut stream.init;
                init.list
                    .push((root.timeline.building_frame(), base | *sprite_id as u32, block));
                init.done.push(false);
                continue;
            }
            Tag::DefineSound { id, .. } => p.audio.preload.push_back(base | *id as u32),
            _ => {}
        }
        crate::frame_tag(&mut p.library, root, &tag, version);
    }
    p.library.base = old_base;
    std::mem::swap(&mut p.library.jpeg_tables, &mut stream.tables);
    let ready = root.timeline.frames_loaded() > 0 || last;
    p.library.insert(base, Character::Sprite(sprite));
    if ready && !stream.as3 {
        let w = &mut st(cx).swfs[i];
        let movie = w.legacy.get_or_insert_with(|| Box::new(super::legacy::Movie::new(header)));
        movie.init.list.append(&mut stream.init.list);
        movie.init.done.append(&mut stream.init.done);
        movie.complete = last;
    }
    Ok(ready)
}

fn active(cx: &mut Cx, i: usize, loader: ObjRef) -> bool {
    let w = &st(cx).swfs[i];
    w.loader == Some(loader) && w.stream.is_some()
}

/// Publish only complete frames. An event handler may close, unload, or
/// replace this request, including from inside the child's constructor.
pub fn receive(cx: &mut Cx, loader: ObjRef, i: usize, result: Result<Vec<u8>, String>, total: Option<u32>, last: bool) {
    let Some(info) = st(cx).swfs[i].info else { return };
    let t = Value::Obj(loader);
    let Some(parent) = node_of(cx, &t) else { return };
    let v = Value::Obj(info);
    rooted(cx, &[&t, &v], |cx| {
        let Some(mut stream) = st(cx).swfs[i].stream.take() else {
            return;
        };
        let ready = match result.and_then(|data| decode(cx, i, &mut stream, data, last)) {
            Ok(ready) => ready,
            Err(e) => {
                net::cancel(cx, loader);
                net::io_error(cx, &v, e);
                return;
            }
        };
        let first = !stream.opened;
        stream.opened = true;
        let loaded = stream.raw.len() as u32;
        let total = if last { loaded } else { total.unwrap_or(0) };
        let w = &mut st(cx).swfs[i];
        w.bytes_loaded = loaded;
        w.bytes_total = total;
        w.stream = Some(stream);
        if first {
            super::events::fire(cx, &v, "Event", "open", &[]);
            if !active(cx, i, loader) {
                return;
            }
        }
        super::events::fire(
            cx,
            &v,
            "ProgressEvent",
            "progress",
            &[false.into(), false.into(), (loaded as f64).into(), (total as f64).into()],
        );
        if !active(cx, i, loader) {
            return;
        }
        if ready && st(cx).swfs[i].root.is_none() {
            let base = (i as u32) << 16;
            let Some(root) = pl(cx).make_node(base, &PlaceState::default(), 0) else {
                return;
            };
            st(cx).swfs[i].root = Some(root);
            if st(cx).swfs[i].legacy.is_some() {
                // AVM1 displays children by depth. Only the wrapper belongs
                // to AS3, so its children never run the AS3 frame cycle.
                if let Some(n) = pl(cx).tree.get_mut(root) {
                    n.list = None;
                }
                if let Some(a) = pl(cx).a3m(root) {
                    a.legacy = true;
                    a.kids_off = true;
                }
            }
            pl(cx).tree.link(parent, root, 0);
            frame::enter_frame(cx, root);
            if !active(cx, i, loader) {
                return;
            }
            frame::construct_frame(cx, root);
            if !active(cx, i, loader) {
                return;
            }
            // Frame one has been placed. Its scripts must run before advancing.
            if let Some(a) = pl(cx).a3m(root) {
                a.skip_next = true;
            }
            if !pl(cx).on_stage(parent) && !st(cx).orphans.contains(&parent) {
                st(cx).orphans.push(parent);
            }
            super::events::fire(cx, &v, "Event", "init", &[]);
        }
        if last && active(cx, i, loader) {
            let w = &mut st(cx).swfs[i];
            w.bytes = w.stream.take().map(|s| s.raw.into());
            super::events::fire(cx, &v, "Event", "complete", &[]);
        }
    });
}
pub const PACK: Pack = Pack {
    decls: "",
    allocs: &[("ByteArray", bytes)],
    fns: &[
        ("Loader", |cx, t, _| {
            // A Loader is a container but does not run Sprite's constructor.
            // Include its content in the construction pass on every frame.
            let id = me(cx, t)?;
            if let Some(a) = pl(cx).a3m(id) {
                a.initialized = true;
            }
            U
        }),
        ("Loader.contentLoaderInfo", info),
        ("Loader.uncaughtErrorEvents", |cx, t, _| {
            let v = info(cx, t, &[])?;
            cx.get_public(&v, "uncaughtErrorEvents")
        }),
        ("Loader.content", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            Ok(p.tree.children(id).next().and_then(|c| p.obj(c)).into())
        }),
        ("Loader.load", |cx, t, a| load(cx, t, a, false)),
        ("Loader.loadBytes", |cx, t, a| load(cx, t, a, true)),
        ("Loader.unload", unload),
        ("Loader.unloadAndStop", unload),
        ("Loader.close", |cx, t, _| {
            let o = cx.this_obj(t)?;
            net::cancel(cx, o);
            for w in &mut st(cx).swfs {
                if w.loader == Some(o) {
                    w.stream = None;
                }
            }
            U
        }),
    ],
};

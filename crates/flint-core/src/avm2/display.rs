//! The display classes: DisplayObject and its containers, MovieClip,
//! SimpleButton, Stage and Bitmap, over the display tree.

use flint_avm1::{Avm1Host, ClipProp};
use flint_avm2::{ClassId, Cx, NativeData, ObjRef, Pack, Res, Value};
use flint_swf::BlendMode as B;

use super::frame::{self, object_for};
use super::{bitmap, events, geom, me, node_of, pl, st};
use crate::avm::{EMPTY_SPRITE, norm_deg, pack};
use crate::display::{ClipState, Node, NodeId, NodeKind};
use crate::geom::{Bounds, Matrix};
use crate::library::{Character, CharacterId};
use crate::timeline::PlaceState;
use crate::Player;

/// A Bitmap with no BitmapData.
pub const NO_BITMAP: CharacterId = 0xFFFF_FFFF;

const BLEND: [(&str, B); 15] = [
    ("normal", B::Normal),
    ("layer", B::Layer),
    ("multiply", B::Multiply),
    ("screen", B::Screen),
    ("lighten", B::Lighten),
    ("darken", B::Darken),
    ("difference", B::Difference),
    ("add", B::Add),
    ("subtract", B::Subtract),
    ("invert", B::Invert),
    ("alpha", B::Alpha),
    ("erase", B::Erase),
    ("overlay", B::Overlay),
    ("hardlight", B::HardLight),
    ("shader", B::Normal),
];

pub fn blend_named(s: &str) -> Option<B> {
    BLEND.iter().find(|b| b.0 == s).map(|b| b.1)
}

const U: Res<Value> = Ok(Value::Undefined);

fn get1(cx: &mut Cx, t: &Value, p: ClipProp) -> Res<Value> {
    let id = me(cx, t)?;
    Ok(match Avm1Host::get_clip_prop(pl(cx), pack(id), p) {
        flint_avm1::Value::Number(n) => Value::Number(n),
        _ => Value::Number(0.0),
    })
}


fn scale(cx: &mut Cx, t: &Value, a: &[Value], x: bool) -> Res<Value> {
    let id = me(cx, t)?;
    let v = cx.num(a, 0, 0.0)?;
    let v = if v.is_nan() { 0.0 } else { v };
    let p = pl(cx);
    let mut f = p.xform(id);
    let o = if x { &mut f.sx } else { &mut f.sy };
    if *o != v {
        *o = v;
        p.set_xform(id, f);
    }
    U
}

/// Width and height: an axis that shows nothing scales to nothing.
fn size(cx: &mut Cx, t: &Value, a: &[Value], p: ClipProp) -> Res<Value> {
    let id = me(cx, t)?;
    let v = cx.num(a, 0, 0.0)?;
    if v.is_nan() || v < 0.0 {
        return U;
    }
    let pr = pl(cx);
    if pr.field(id).is_none() {
        let b = pr.local_bounds(id);
        let w = if p == ClipProp::Width { b.width() } else { b.height() };
        if b.is_empty() || w <= 0.0 {
            let mut x = pr.xform(id);
            if p == ClipProp::Width {
                x.sx = 0.0;
            } else {
                x.sy = 0.0;
            }
            pr.set_xform(id, x);
            return U;
        }
        // From a zero scale there is nothing to stretch.
        let mut x = pr.xform(id);
        if x.sx == 0.0 && p == ClipProp::Width || x.sy == 0.0 && p == ClipProp::Height {
            if p == ClipProp::Width {
                x.sx = 1.0;
            } else {
                x.sy = 1.0;
            }
            pr.set_xform(id, x);
        }
    }
    Avm1Host::set_clip_prop(pr, pack(id), p, flint_avm1::Value::Number(v));
    U
}

fn obj_of(cx: &mut Cx, id: NodeId) -> Value {
    let Some(kind) = pl(cx).tree.get(id).map(|n| n.kind) else {
        return Value::Null;
    };
    match kind {
        // Not constructed yet.
        NodeKind::Clip(_) | NodeKind::Button(_) | NodeKind::EditText(_) => pl(cx).obj(id).into(),
        _ => object_for(cx, id).unwrap_or(Value::Null),
    }
}

fn kids(cx: &mut Cx, id: NodeId) -> Vec<NodeId> {
    pl(cx).tree.children(id).collect()
}

fn bool_get(cx: &mut Cx, t: &Value, f: impl Fn(&super::As3) -> bool) -> Res<Value> {
    let id = me(cx, t)?;
    Ok(Value::Bool(pl(cx).a3(id).is_some_and(f)))
}

fn bool_set(cx: &mut Cx, t: &Value, a: &[Value], f: impl Fn(&mut super::As3, bool)) -> Res<Value> {
    let id = me(cx, t)?;
    let v = cx.boolean(a, 0, false);
    if let Some(x) = pl(cx).a3m(id) {
        f(x, v);
    }
    U
}

/// What a class makes: what its linked symbol is, else what the built-in
/// class it extends is.
fn alloc(cx: &mut Cx, c: ClassId) -> Res<NativeData> {
    if let Some(n) = st(cx).adopt.take() {
        return Ok(NativeData::Display(pack(n)));
    }
    let supers = cx.avm.class(c).supers.clone();
    let symbol = supers.iter().rev().find_map(|s| st(cx).symbols.get(s).copied());
    let native = events::native_class(cx, c);
    let name = cx.avm.names.str(cx.avm.class(native).name.name).to_string();
    let is = |n: &str| cx.avm.is_subclass(c, cx.avm.native_class(n));
    let (clip, mc) = (is("Sprite"), is("MovieClip"));
    let container = clip || is("Loader") || is("TextLine");
    let mut node = match name.as_str() {
        _ if container => Node::new(NodeKind::Clip(ClipState { sprite: EMPTY_SPRITE, frame: 1, playing: false }), 0),
        "Shape" | "Video" | "AVM1Movie" => Node::new(NodeKind::Clip(ClipState { sprite: EMPTY_SPRITE, frame: 1, playing: false }), 0),
        "Bitmap" => Node::new(NodeKind::Bitmap(NO_BITMAP), 0),
        "TextField" => {
            let mut n = Node::new(NodeKind::EditText(EMPTY_SPRITE), 0);
            let mut f = crate::text::TextField::new(100.0, 100.0);
            f.selectable = true;
            n.text = Some(Box::new(f));
            n
        }
        "SimpleButton" => Node::new(NodeKind::Button(NO_BITMAP), 0),
        _ => return Err(cx.arg_error(2012, &format!("{name}$ class cannot be instantiated."))),
    };
    let p = pl(cx);
    let mut id = None;
    if let Some(ch) = symbol {
        let fits = match p.library.get(ch) {
            Some(Character::Sprite(_)) => clip,
            Some(Character::Button(_)) => name == "SimpleButton",
            Some(Character::EditText(_)) => name == "TextField",
            Some(Character::Bitmap(_)) => name == "Bitmap",
            _ => false,
        };
        if fits {
            id = p.make_node(ch, &PlaceState::default(), 0);
        }
    }
    let id = match id {
        Some(i) => i,
        None => {
            if matches!(node.kind, NodeKind::Clip(_) | NodeKind::Button(_)) {
                node.list = Some(Vec::new());
            }
            node.script.as3 = Some(Box::default());
            p.tree.add_orphan(node)
        }
    };
    p.instances += 1;
    let name_ = format!("instance{}", p.instances);
    if let Some(n) = p.tree.get_mut(id) {
        n.name = Some(name_);
    }
    if let Some(a) = p.a3m(id) {
        a.by_script = true;
        a.shape = !container && matches!(name.as_str(), "Shape" | "Video" | "AVM1Movie");
    }
    if symbol.is_some() && p.clip(id).is_some() {
        frame::enter_frame(cx, id);
        let p = pl(cx);
        if let Some(a) = p.a3m(id) {
            a.skip_next = true;
        }
        if !mc {
            p.set_clip_playing(id, false);
        }
    }
    // `new` on a linked button: the timeline path builds these itself.
    if name == "SimpleButton" && symbol.is_some() && frame::build_states(cx, id) {
        frame::set_button_state(pl(cx), id, 0);
    }
    if mc {
        st(cx).orphans.push(id);
    }
    Ok(NativeData::Display(pack(id)))
}

fn add_arg(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<(NodeId, NodeId)> {
    let id = me(cx, t)?;
    let Some(c) = a.first().and_then(|v| node_of(cx, v)) else {
        return Err(cx.null_param("child"));
    };
    Ok((id, c))
}

/// Puts a child into a container, taking it from where it was.
pub fn add_child(cx: &mut Cx, parent: NodeId, child: NodeId, at: Option<usize>) -> Res<()> {
    if parent == child {
        return Err(cx.arg_error(2024, "An object cannot be added as a child of itself."));
    }
    let p = pl(cx);
    let mut up = p.tree.get(parent).and_then(|n| n.parent);
    while let Some(u) = up {
        if u == child {
            return Err(cx.arg_error(2150, "An object cannot be added as a child to one of it's children (or children's children, etc.)."));
        }
        up = p.tree.get(u).and_then(|n| n.parent);
    }
    let old = p.tree.get(child).and_then(|n| n.parent);
    if old == Some(parent) {
        let len = p.tree.children(parent).count();
        move_child(p, parent, child, at.unwrap_or(len));
        return Ok(());
    }
    if old.is_some() {
        frame::remove_child(cx, child);
    }
    let p = pl(cx);
    // A listener of `removed` may have put it somewhere already.
    if p.tree.get(child).and_then(|n| n.parent).is_some() {
        p.tree.unlink(child);
    }
    if let Some(n) = p.tree.get_mut(child) {
        n.placed_by_timeline = false;
        n.clip_depth = None;
        n.depth = 0;
    }
    if let Some(a) = p.a3m(child) {
        a.by_script = true;
    }
    p.tree.link(parent, child, at.unwrap_or(usize::MAX));
    if let Some(o) = p.obj(child) {
        let v = Value::Obj(o);
        events::fire(cx, &v, "Event", "added", &[true.into()]);
        if pl(cx).on_stage(child) {
            events::tree_event(cx, child, "addedToStage");
        }
    }
    Ok(())
}

fn move_child(p: &mut Player, parent: NodeId, child: NodeId, at: usize) {
    if let Some(l) = p.tree.get_mut(parent).and_then(|n| n.list.as_mut()) {
        if let Some(i) = l.iter().position(|c| *c == child) {
            if i == at {
                return;
            }
            l.remove(i);
            let at = at.min(l.len());
            l.insert(at, child);
        }
    }
    p.tree.mark_dirty(parent);
}

fn index_arg(cx: &mut Cx, a: &[Value], i: usize, len: usize) -> Res<usize> {
    let n = cx.int(a, i, 0)?;
    if n < 0 || n as usize > len {
        return Err(cx.range_error(2006, "The supplied index is out of bounds."));
    }
    Ok(n as usize)
}

fn not_child<T>(cx: &mut Cx) -> Res<T> {
    Err(cx.arg_error(2025, "The supplied DisplayObject must be a child of the caller."))
}

fn take_child(cx: &mut Cx, c: NodeId) {
    let v = obj_of(cx, c);
    if let Some(n) = pl(cx).tree.get_mut(c) {
        n.placed_by_timeline = false;
    }
    if let Some(a) = pl(cx).a3m(c) {
        a.by_script = true;
    }
    super::rooted(cx, &[&v], |cx| frame::remove_child(cx, c));
}

// MovieClip frames.

fn sprite_of(cx: &mut Cx, id: NodeId) -> CharacterId {
    pl(cx).clip(id).map_or(EMPTY_SPRITE, |c| c.sprite)
}

/// (first frame, name, frames) of the scenes of a clip.
fn scenes(cx: &mut Cx, id: NodeId) -> Vec<(u16, String, u16)> {
    let p = pl(cx);
    let Some(c) = p.clip(id) else {
        return Vec::new();
    };
    let total = p.frames_of(&c).0;
    let mut l = p.sprite_with(c.sprite, |s| s.scenes.clone()).unwrap_or_default();
    if l.is_empty() {
        l.push((1, if c.sprite & 0xFFFF == 0 { "Scene 1".into() } else { String::new() }));
    }
    l.sort_by_key(|s| s.0);
    (0..l.len())
        .map(|i| {
            let end = l.get(i + 1).map_or(total + 1, |s| s.0);
            (l[i].0, l[i].1.clone(), end.saturating_sub(l[i].0))
        })
        .collect()
}

fn scene_at(cx: &mut Cx, id: NodeId, f: u16) -> (u16, String, u16) {
    let l = scenes(cx, id);
    l.iter().rev().find(|s| s.0 <= f).or(l.first()).cloned().unwrap_or((1, String::new(), 1))
}

fn cur(cx: &mut Cx, id: NodeId) -> u16 {
    pl(cx).clip(id).map_or(1, |c| c.frame.max(1))
}

fn labels(cx: &mut Cx, id: NodeId) -> Vec<(u16, String)> {
    let s = sprite_of(cx, id);
    let mut l = pl(cx).sprite_with(s, |s| s.labels.clone()).unwrap_or_default();
    l.sort_by_key(|x| x.0);
    l
}

fn label_array(cx: &mut Cx, id: NodeId, s: &(u16, String, u16)) -> Res<Value> {
    let mut out = Vec::new();
    for (f, name) in labels(cx, id) {
        if f >= s.0 && f < s.0 + s.2.max(1) {
            let c = cx.avm.native_class("FrameLabel");
            let o = cx.allocate(c)?;
            let n = cx.avm.class(c).slots.len();
            cx.set_slot(&o, n - 2, name.into());
            cx.set_slot(&o, n - 1, Value::Int((f - s.0 + 1) as i32));
            out.push(o);
        }
    }
    Ok(cx.avm.new_array(out))
}

fn scene_obj(cx: &mut Cx, id: NodeId, s: &(u16, String, u16)) -> Res<Value> {
    let l = label_array(cx, id, s)?;
    let c = cx.avm.native_class("Scene");
    let o = cx.allocate(c)?;
    cx.set_slot(&o, 0, s.1.clone().into());
    cx.set_slot(&o, 1, l);
    cx.set_slot(&o, 2, Value::Int(s.2 as i32));
    Ok(o)
}

fn go(cx: &mut Cx, t: &Value, a: &[Value], play: bool) -> Res<Value> {
    let id = me(cx, t)?;
    let scene = cx.opt_str(a, 1)?;
    let now = cur(cx, id);
    let s = match scene {
        Some(n) => {
            let n = n.to_string();
            match scenes(cx, id).into_iter().find(|s| s.1 == n) {
                Some(s) => s,
                None => return Err(cx.arg_error(2108, &format!("Scene {n} was not found."))),
            }
        }
        None => scene_at(cx, id, now),
    };
    let f = match a.first() {
        None => return Err(cx.arg_error(1063, "Argument count mismatch.")),
        Some(v) if v.is_numeric() => {
            let n = cx.to_int(v)?;
            (n.max(1) as i64 + s.0 as i64 - 1).min(u16::MAX as i64) as u16
        }
        Some(v) => {
            let l = cx.to_str(v)?.to_string();
            let in_scene = labels(cx, id).into_iter().filter(|x| x.0 >= s.0 && x.0 < s.0 + s.2).find(|x| x.1 == l);
            let any = match in_scene {
                Some(x) => Some(x.0),
                None => pl(cx).frame_of_label(id, &l),
            };
            match any {
                Some(f) => f,
                None => match l.trim().parse::<f64>() {
                    Ok(n) => (n.max(1.0) as i64 + s.0 as i64 - 1).min(u16::MAX as i64) as u16,
                    Err(_) => {
                        let n = pl(cx).tree.get(id).and_then(|n| n.name.clone()).unwrap_or_default();
                        return Err(cx.arg_error(2109, &format!("Frame label {l} not found in scene {n}.")));
                    }
                },
            }
        }
    };
    frame::goto(cx, id, f, play);
    U
}

// Buttons.

fn button_get(cx: &mut Cx, t: &Value, i: usize) -> Res<Value> {
    let id = me(cx, t)?;
    let s = pl(cx).a3(id).and_then(|a| a.states[i]);
    Ok(match s {
        Some(s) => obj_of(cx, s),
        None => Value::Null,
    })
}

fn button_set(cx: &mut Cx, t: &Value, v: Option<&Value>, i: usize) -> Res<Value> {
    let id = me(cx, t)?;
    let new = v.and_then(|v| node_of(cx, v));
    let p = pl(cx);
    let old = p.a3(id).and_then(|a| a.states[i]);
    if old == new {
        return U;
    }
    let shown = p.tree.children(id).next();
    if let Some(n) = new {
        if p.tree.get(n).and_then(|n| n.parent).is_some_and(|q| q != id) {
            p.tree.unlink(n);
        }
    }
    if let Some(a) = p.a3m(id) {
        a.states[i] = new;
    }
    if let Some(n) = new.and_then(|n| p.tree.get_mut(n)) {
        n.holder = Some(id);
    }
    p.tree.unsettle(id);
    let state = match p.tree.get(id).map(|n| n.script.button_state) {
        Some(crate::display::BUTTON_OVER) => 1,
        Some(crate::display::BUTTON_DOWN) => 2,
        _ => 0,
    };
    if state == i || shown == old && old.is_some() && state == i {
        if let (None, Some(s)) = (new, shown) {
            p.tree.unlink(s);
        }
        frame::set_button_state(p, id, state);
    }
    U
}

/// The bounds of a node in another's coordinates (or its own), in pixels.
fn bounds_in(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let id = me(cx, t)?;
    let space = a.first().and_then(|v| node_of(cx, v));
    let p = pl(cx);
    if p.field(id).is_some() {
        p.field_layout(id);
    }
    let local = p.local_bounds(id);
    if local.is_empty() {
        return geom::rect(cx, 0.0, 0.0, 0.0, 0.0);
    }
    let m = match space {
        None => Matrix::IDENTITY,
        Some(s) if s == id => Matrix::IDENTITY,
        Some(s) => match p.world_matrix(s).invert() {
            Some(i) => i.mul(&p.world_matrix(id)),
            None => Matrix::IDENTITY,
        },
    };
    let b = local.transform(&m);
    let q = |v: f32| (v.round() / 20.0) as f64;
    geom::rect(cx, q(b.x0), q(b.y0), q(b.x1) - q(b.x0), q(b.y1) - q(b.y0))
}

pub const PACK: Pack = Pack {
    decls: "",
    fns: &[
        ("DisplayObject", |_, _, _| U),
        ("DisplayObject.x", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Number(pl(cx).tree.get(id).map_or(0.0, |n| (n.matrix.tx + corner(n).0) as f64 / 20.0)))
        }),
        ("DisplayObject.x=", |cx, t, a| set_pos(cx, t, a, true)),
        ("DisplayObject.y", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Number(pl(cx).tree.get(id).map_or(0.0, |n| (n.matrix.ty + corner(n).1) as f64 / 20.0)))
        }),
        ("DisplayObject.y=", |cx, t, a| set_pos(cx, t, a, false)),
        ("DisplayObject.scaleX", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Number(pl(cx).xform(id).sx))
        }),
        ("DisplayObject.scaleX=", |cx, t, a| scale(cx, t, a, true)),
        ("DisplayObject.scaleY", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Number(pl(cx).xform(id).sy))
        }),
        ("DisplayObject.scaleY=", |cx, t, a| scale(cx, t, a, false)),
        ("DisplayObject.rotation", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Number(norm_deg(pl(cx).xform(id).rot.to_degrees())))
        }),
        ("DisplayObject.rotation=", |cx, t, a| {
            let id = me(cx, t)?;
            let v = cx.num(a, 0, 0.0)?;
            let v = if v.is_finite() { v } else { 0.0 };
            let p = pl(cx);
            let mut x = p.xform(id);
            x.rot = norm_deg(v).to_radians();
            p.set_xform(id, x);
            U
        }),
        ("DisplayObject.width", |cx, t, _| get1(cx, t, ClipProp::Width)),
        ("DisplayObject.width=", |cx, t, a| size(cx, t, a, ClipProp::Width)),
        ("DisplayObject.height", |cx, t, _| get1(cx, t, ClipProp::Height)),
        ("DisplayObject.height=", |cx, t, a| size(cx, t, a, ClipProp::Height)),
        ("DisplayObject.mouseX", |cx, t, _| get1(cx, t, ClipProp::XMouse)),
        ("DisplayObject.mouseY", |cx, t, _| get1(cx, t, ClipProp::YMouse)),
        ("DisplayObject.alpha", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Number(pl(cx).tree.get(id).map_or(1.0, |n| n.cxform.mult[3] as f64)))
        }),
        ("DisplayObject.alpha=", |cx, t, a| {
            let id = me(cx, t)?;
            let v = cx.num(a, 0, 0.0)?;
            // Kept as 8.8 fixed point.
            let v = (v * 256.0).clamp(-32768.0, 32767.0) as i32 as f32 / 256.0;
            let p = pl(cx);
            if let Some(n) = p.tree.get_mut(id) {
                n.script.transformed = true;
                if n.cxform.mult[3] == v {
                    return U;
                }
                n.cxform.mult[3] = v;
            }
            p.tree.mark_dirty(id);
            U
        }),
        ("DisplayObject.visible", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Bool(pl(cx).tree.get(id).is_none_or(|n| n.visible)))
        }),
        ("DisplayObject.visible=", |cx, t, a| {
            let id = me(cx, t)?;
            let v = cx.boolean(a, 0, false);
            let p = pl(cx);
            if let Some(n) = p.tree.get_mut(id) {
                if n.visible != v {
                    n.visible = v;
                    p.tree.mark_dirty(id);
                }
            }
            U
        }),
        ("DisplayObject.name", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            if Some(id) == p.as3.as_ref().map(|s| s.stage) {
                return Ok(Value::Null);
            }
            Ok(p.tree.get(id).and_then(|n| n.name.clone()).map_or(Value::Null, Value::from))
        }),
        ("DisplayObject.name=", |cx, t, a| {
            let id = me(cx, t)?;
            let s = cx.string(a, 0, "")?.to_string();
            if let Some(n) = pl(cx).tree.get_mut(id) {
                n.name = Some(s);
            }
            U
        }),
        ("DisplayObject.parent", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            Ok(p.tree.get(id).and_then(|n| n.parent).and_then(|q| p.obj(q)).into())
        }),
        ("DisplayObject.root", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            Ok(p.root_of(id).and_then(|q| p.obj(q)).into())
        }),
        ("DisplayObject.stage", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(if pl(cx).on_stage(id) { st(cx).stage_obj.into() } else { Value::Null })
        }),
        ("DisplayObject.loaderInfo", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            let Some(r) = p.root_of(id) else {
                return Ok(Value::Null);
            };
            let i = p.swf_of(r);
            Ok(st(cx).swfs[i].info.into())
        }),
        ("DisplayObject.cacheAsBitmap", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Bool(pl(cx).tree.get(id).is_some_and(|n| n.cache_as_bitmap || !n.filters.is_empty())))
        }),
        ("DisplayObject.cacheAsBitmap=", |cx, t, a| {
            let id = me(cx, t)?;
            let v = cx.boolean(a, 0, false);
            let p = pl(cx);
            if let Some(n) = p.tree.get_mut(id) {
                n.cache_as_bitmap = v;
            }
            p.tree.mark_dirty(id);
            U
        }),
        ("DisplayObject.blendMode", |cx, t, _| {
            let id = me(cx, t)?;
            let b = pl(cx).tree.get(id).map_or(B::Normal, |n| n.blend);
            Ok(BLEND.iter().find(|x| x.1 == b).map_or("normal", |x| x.0).into())
        }),
        ("DisplayObject.blendMode=", |cx, t, a| {
            let id = me(cx, t)?;
            let Some(s) = cx.opt_str(a, 0)? else {
                return Err(cx.null_param("blendMode"));
            };
            match blend_named(&s.to_string()) {
                Some(b) => Avm1Host::set_blend_mode(pl(cx), pack(id), b),
                None => return Err(cx.arg_error(2008, "Parameter blendMode must be one of the accepted values.")),
            }
            U
        }),
        ("DisplayObject.filters", |cx, t, _| {
            let id = me(cx, t)?;
            let f = pl(cx).tree.get(id).map(|n| n.filters.clone()).unwrap_or_default();
            let mut out = Vec::new();
            for f in &f {
                out.push(geom::filter_obj(cx, f)?);
            }
            Ok(cx.avm.new_array(out))
        }),
        ("DisplayObject.filters=", |cx, t, a| {
            let id = me(cx, t)?;
            let items = a.first().map(|v| flint_avm2::builtins::array::items(cx, v)).unwrap_or_default();
            let mut l = Vec::new();
            for v in items {
                l.extend(geom::filter_of(cx, &v)?);
            }
            let p = pl(cx);
            if !(l.is_empty() && p.tree.get(id).is_some_and(|n| n.filters.is_empty())) {
                Avm1Host::set_filters(p, pack(id), l);
            }
            U
        }),
        ("DisplayObject.mask", |cx, t, _| {
            let id = me(cx, t)?;
            let m = pl(cx).tree.get(id).and_then(|n| n.script.masked_by);
            Ok(m.map_or(Value::Null, |m| obj_of(cx, m)))
        }),
        ("DisplayObject.mask=", |cx, t, a| {
            let id = me(cx, t)?;
            let m = a.first().and_then(|v| node_of(cx, v)).map(pack);
            Avm1Host::set_mask(pl(cx), pack(id), m);
            U
        }),
        ("DisplayObject.scrollRect", |cx, t, _| {
            let id = me(cx, t)?;
            match pl(cx).tree.get(id).and_then(|n| n.scroll) {
                Some(b) => {
                    let q = |v: f32| v as f64 / 20.0;
                    geom::rect(cx, q(b.x0), q(b.y0), q(b.x1 - b.x0), q(b.y1 - b.y0))
                }
                None => Ok(Value::Null),
            }
        }),
        ("DisplayObject.scrollRect=", |cx, t, a| {
            let id = me(cx, t)?;
            let r = a.first().and_then(|v| geom::read_rect(cx, v));
            let p = pl(cx);
            if let Some(n) = p.tree.get_mut(id) {
                n.scroll = r.map(|[x, y, w, h]| {
                    let q = |v: f64| (v * 20.0) as i32 as f32;
                    Bounds::new(q(x), q(y), q(x + w), q(y + h))
                });
            }
            p.tree.mark_dirty(id);
            U
        }),
        ("DisplayObject.transform", |cx, t, _| {
            let c = cx.avm.native_class("Transform");
            let o = cx.allocate(c)?;
            cx.set_slot(&o, 0, t.clone());
            Ok(o)
        }),
        ("DisplayObject.transform=", |cx, t, a| {
            let id = me(cx, t)?;
            let src = a.first().map(|v| cx.slot(v, 0)).and_then(|v| node_of(cx, &v));
            let Some(src) = src else {
                return Err(cx.null_param("transform"));
            };
            let p = pl(cx);
            let (m, c) = p.tree.get(src).map(|n| (n.matrix, n.cxform)).unwrap_or_default();
            if let Some(n) = p.tree.get_mut(id) {
                n.matrix = m;
                n.cxform = c;
                n.script.xform = None;
                n.script.transformed = true;
            }
            p.tree.mark_dirty(id);
            U
        }),
        ("DisplayObject.hitTestPoint", |cx, t, a| {
            let id = me(cx, t)?;
            let (x, y) = (cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            let shape = cx.boolean(a, 2, false);
            let p = pl(cx);
            let (sx, sy) = ((x * 20.0) as f32, (y * 20.0) as f32);
            if !shape {
                let b = p.local_bounds(id).transform(&p.world_matrix(id));
                return Ok(Value::Bool(!b.is_empty() && sx >= b.x0 && sx <= b.x1 && sy >= b.y0 && sy <= b.y1));
            }
            let pm = p.tree.get(id).and_then(|n| n.parent).map(|q| p.world_matrix(q)).unwrap_or_default();
            let Some(inv) = pm.invert() else {
                return Ok(false.into());
            };
            let (px, py) = inv.apply(sx, sy);
            Ok(Value::Bool(crate::hit::node_hit(&p.tree, &p.library, id, px, py, true, false)))
        }),
        ("DisplayObject.hitTestObject", |cx, t, a| {
            let id = me(cx, t)?;
            let Some(o) = a.first().and_then(|v| node_of(cx, v)) else {
                return Err(cx.null_param("obj"));
            };
            Ok(Value::Bool(Avm1Host::hit_test_clip(pl(cx), pack(id), pack(o))))
        }),
        ("DisplayObject.localToGlobal", |cx, t, a| convert(cx, t, a, true)),
        ("DisplayObject.globalToLocal", |cx, t, a| convert(cx, t, a, false)),
        ("DisplayObject.getBounds", bounds_in),
        ("DisplayObject.getRect", bounds_in),
        // Interactive objects.
        ("InteractiveObject.mouseEnabled", |cx, t, _| bool_get(cx, t, |a| !a.mouse_off)),
        ("InteractiveObject.mouseEnabled=", |cx, t, a| bool_set(cx, t, a, |x, v| x.mouse_off = !v)),
        ("InteractiveObject.doubleClickEnabled", |cx, t, _| bool_get(cx, t, |a| a.double)),
        ("InteractiveObject.doubleClickEnabled=", |cx, t, a| bool_set(cx, t, a, |x, v| x.double = v)),
        ("DisplayObjectContainer.mouseChildren", |cx, t, _| bool_get(cx, t, |a| !a.kids_off)),
        ("DisplayObjectContainer.mouseChildren=", |cx, t, a| bool_set(cx, t, a, |x, v| x.kids_off = !v)),
        // Containers.
        ("DisplayObjectContainer.numChildren", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Int(pl(cx).tree.children(id).count() as i32))
        }),
        ("DisplayObjectContainer.addChild", |cx, t, a| {
            let (id, c) = add_arg(cx, t, a)?;
            add_child(cx, id, c, None)?;
            Ok(a[0].clone())
        }),
        ("DisplayObjectContainer.addChildAt", |cx, t, a| {
            let (id, c) = add_arg(cx, t, a)?;
            let len = pl(cx).tree.children(id).count();
            let at = index_arg(cx, a, 1, len)?;
            add_child(cx, id, c, Some(at))?;
            Ok(a[0].clone())
        }),
        ("DisplayObjectContainer.removeChild", |cx, t, a| {
            let (id, c) = add_arg(cx, t, a)?;
            if pl(cx).tree.get(c).and_then(|n| n.parent) != Some(id) {
                return not_child(cx);
            }
            take_child(cx, c);
            Ok(a[0].clone())
        }),
        ("DisplayObjectContainer.removeChildAt", |cx, t, a| {
            let id = me(cx, t)?;
            let k = kids(cx, id);
            let i = index_arg(cx, a, 0, k.len().max(1) - 1)?;
            let Some(c) = k.get(i).copied() else {
                return Err(cx.range_error(2006, "The supplied index is out of bounds."));
            };
            let v = obj_of(cx, c);
            take_child(cx, c);
            Ok(v)
        }),
        ("DisplayObjectContainer.removeChildren", |cx, t, a| {
            let id = me(cx, t)?;
            let k = kids(cx, id);
            let from = cx.int(a, 0, 0)?;
            let to = cx.int(a, 1, i32::MAX)?;
            if k.is_empty() && from == 0 && to == i32::MAX {
                return U;
            }
            let to = if to == i32::MAX { k.len() as i32 - 1 } else { to };
            if from < 0 || to < from || to as usize >= k.len() {
                return Err(cx.range_error(2006, "The supplied index is out of bounds."));
            }
            for c in &k[from as usize..=to as usize] {
                if pl(cx).tree.get(*c).and_then(|n| n.parent) == Some(id) {
                    take_child(cx, *c);
                }
            }
            U
        }),
        ("DisplayObjectContainer.contains", |cx, t, a| {
            let id = me(cx, t)?;
            let mut c = a.first().and_then(|v| node_of(cx, v));
            while let Some(x) = c {
                if x == id {
                    return Ok(true.into());
                }
                c = pl(cx).tree.get(x).and_then(|n| n.parent);
            }
            Ok(false.into())
        }),
        ("DisplayObjectContainer.getChildAt", |cx, t, a| {
            let id = me(cx, t)?;
            let i = cx.int(a, 0, 0)?;
            let c = pl(cx).tree.children(id).nth(if i < 0 { usize::MAX } else { i as usize });
            match c {
                Some(c) => Ok(obj_of(cx, c)),
                None => Err(cx.range_error(2006, "The supplied index is out of bounds.")),
            }
        }),
        ("DisplayObjectContainer.getChildByName", |cx, t, a| {
            let id = me(cx, t)?;
            let s = cx.string(a, 0, "")?.to_string();
            let p = pl(cx);
            let c = p.tree.children(id).find(|c| p.tree.get(*c).is_some_and(|n| n.name.as_deref() == Some(&s)));
            Ok(c.map_or(Value::Null, |c| obj_of(cx, c)))
        }),
        ("DisplayObjectContainer.getChildIndex", |cx, t, a| {
            let (id, c) = add_arg(cx, t, a)?;
            match frame::position(pl(cx), id, c) {
                Some(i) => Ok(Value::Int(i as i32)),
                None => not_child(cx),
            }
        }),
        ("DisplayObjectContainer.setChildIndex", |cx, t, a| {
            let (id, c) = add_arg(cx, t, a)?;
            let len = pl(cx).tree.children(id).count();
            if frame::position(pl(cx), id, c).is_none() {
                return not_child(cx);
            }
            let i = index_arg(cx, a, 1, len - 1)?;
            move_child(pl(cx), id, c, i);
            U
        }),
        ("DisplayObjectContainer.swapChildren", |cx, t, a| {
            let (id, c) = add_arg(cx, t, a)?;
            let d = a.get(1).and_then(|v| node_of(cx, v));
            let p = pl(cx);
            let (i, j) = (frame::position(p, id, c), d.and_then(|d| frame::position(p, id, d)));
            match (i, j) {
                (Some(i), Some(j)) => swap(p, id, i, j),
                _ => return not_child(cx),
            }
            U
        }),
        ("DisplayObjectContainer.swapChildrenAt", |cx, t, a| {
            let id = me(cx, t)?;
            let len = pl(cx).tree.children(id).count();
            if len == 0 {
                return Err(cx.range_error(2006, "The supplied index is out of bounds."));
            }
            let (i, j) = (index_arg(cx, a, 0, len - 1)?, index_arg(cx, a, 1, len - 1)?);
            swap(pl(cx), id, i, j);
            U
        }),
        ("DisplayObjectContainer.stopAllMovieClips", |cx, t, _| {
            let id = me(cx, t)?;
            let mut work = vec![id];
            while let Some(n) = work.pop() {
                pl(cx).set_clip_playing(n, false);
                work.extend(kids(cx, n));
            }
            U
        }),
        ("DisplayObjectContainer.getObjectsUnderPoint", |cx, t, a| {
            let id = me(cx, t)?;
            let Some((x, y)) = a.first().and_then(|v| geom::read_point(cx, v)) else {
                return Err(cx.null_param("point"));
            };
            let mut out = Vec::new();
            under(cx, id, (x * 20.0) as f32, (y * 20.0) as f32, &mut out);
            let mut l = Vec::new();
            for n in out {
                let v = obj_of(cx, n);
                if !v.is_nullish() {
                    l.push(v);
                }
            }
            Ok(cx.avm.new_array(l))
        }),
        // Sprites.
        ("Sprite", |cx, t, _| {
            let id = me(cx, t)?;
            frame::construct_children(cx, id);
            if let Some(a) = pl(cx).a3m(id) {
                a.initialized |= a.by_script;
            }
            U
        }),
        ("Sprite.graphics", graphics),
        ("Shape.graphics", graphics),
        ("Sprite.buttonMode", |cx, t, _| bool_get(cx, t, |a| a.button_mode)),
        ("Sprite.buttonMode=", |cx, t, a| bool_set(cx, t, a, |x, v| x.button_mode = v)),
        ("Sprite.useHandCursor", |cx, t, _| bool_get(cx, t, |a| !a.no_hand)),
        ("Sprite.useHandCursor=", |cx, t, a| bool_set(cx, t, a, |x, v| x.no_hand = !v)),
        ("Sprite.hitArea", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            Ok(p.a3(id).and_then(|a| a.hit_area).and_then(|h| p.obj(h)).into())
        }),
        ("Sprite.hitArea=", |cx, t, a| {
            let id = me(cx, t)?;
            let h = a.first().and_then(|v| node_of(cx, v));
            if let Some(x) = pl(cx).a3m(id) {
                x.hit_area = h;
            }
            U
        }),
        ("Sprite.startDrag", |cx, t, a| {
            let id = me(cx, t)?;
            let lock = cx.boolean(a, 0, false);
            let r = a.get(1).and_then(|v| geom::read_rect(cx, v)).map(|[x, y, w, h]| (x, y, x + w, y + h));
            Avm1Host::start_drag(pl(cx), pack(id), lock, r);
            U
        }),
        ("Sprite.stopDrag", |cx, _, _| {
            pl(cx).drag = None;
            U
        }),
        ("Sprite.dropTarget", |cx, t, _| {
            let id = me(cx, t)?;
            let (x, y) = pl(cx).mouse;
            let stage = st(cx).stage;
            let mut out = Vec::new();
            under(cx, stage, x * 20.0, y * 20.0, &mut out);
            for n in out.into_iter().rev() {
                let mut c = Some(n);
                let mut inside = false;
                while let Some(q) = c {
                    inside |= q == id;
                    c = pl(cx).tree.get(q).and_then(|n| n.parent);
                }
                if !inside {
                    return Ok(obj_of(cx, n));
                }
            }
            Ok(Value::Null)
        }),
        ("Sprite.soundTransform", |cx, t, _| {
            let id = me(cx, t)?;
            let (v, p) = Avm1Host::sound_transform(pl(cx), Some(pack(id)));
            super::media::transform(cx, v / 100.0, p / 100.0)
        }),
        ("Sprite.soundTransform=", |cx, t, a| {
            let id = me(cx, t)?;
            if let Some((v, p)) = a.first().and_then(|v| super::media::read_transform(cx, v)) {
                Avm1Host::set_sound_transform(pl(cx), Some(pack(id)), v * 100.0, p * 100.0);
            }
            U
        }),
        // Movie clips.
        ("MovieClip.currentFrame", |cx, t, _| {
            let id = me(cx, t)?;
            let f = cur(cx, id);
            let s = sprite_of(cx, id);
            let first = if pl(cx).sprite_with(s, |s| s.scenes.len()).unwrap_or(0) > 1 { scene_at(cx, id, f).0 } else { 1 };
            Ok(Value::Int((f - first + 1) as i32))
        }),
        ("MovieClip.totalFrames", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            Ok(Value::Int(p.clip(id).map_or(1, |c| p.frames_of(&c).0) as i32))
        }),
        ("MovieClip.framesLoaded", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            Ok(Value::Int(p.clip(id).map_or(1, |c| p.frames_of(&c).1) as i32))
        }),
        ("MovieClip.isPlaying", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Bool(pl(cx).clip(id).is_some_and(|c| c.playing)))
        }),
        ("MovieClip.currentLabel", |cx, t, _| {
            let id = me(cx, t)?;
            let f = cur(cx, id);
            let s = scene_at(cx, id, f);
            let l = labels(cx, id).into_iter().rev().find(|l| l.0 <= f && l.0 >= s.0);
            Ok(l.map_or(Value::Null, |l| l.1.into()))
        }),
        ("MovieClip.currentFrameLabel", |cx, t, _| {
            let id = me(cx, t)?;
            let f = cur(cx, id);
            Ok(labels(cx, id).into_iter().find(|l| l.0 == f).map_or(Value::Null, |l| l.1.into()))
        }),
        ("MovieClip.currentLabels", |cx, t, _| {
            let id = me(cx, t)?;
            let f = cur(cx, id);
            let s = scene_at(cx, id, f);
            label_array(cx, id, &s)
        }),
        ("MovieClip.currentScene", |cx, t, _| {
            let id = me(cx, t)?;
            let f = cur(cx, id);
            let s = scene_at(cx, id, f);
            scene_obj(cx, id, &s)
        }),
        ("MovieClip.scenes", |cx, t, _| {
            let id = me(cx, t)?;
            let mut out = Vec::new();
            for s in scenes(cx, id) {
                out.push(scene_obj(cx, id, &s)?);
            }
            Ok(cx.avm.new_array(out))
        }),
        ("MovieClip.addFrameScript", |cx, t, a| {
            let id = me(cx, t)?;
            for c in a.chunks(2) {
                let [f, s] = c else { break };
                let f = cx.to_int(f)?;
                let s = s.obj().filter(|_| cx.is_callable(s));
                if (0..u16::MAX as i32).contains(&f) {
                    frame::add_frame_script(cx, id, f as u16 + 1, s);
                }
            }
            U
        }),
        ("MovieClip.gotoAndPlay", |cx, t, a| go(cx, t, a, true)),
        ("MovieClip.gotoAndStop", |cx, t, a| go(cx, t, a, false)),
        ("MovieClip.stop", |cx, t, _| {
            let id = me(cx, t)?;
            pl(cx).set_clip_playing(id, false);
            U
        }),
        ("MovieClip.play", |cx, t, _| {
            let id = me(cx, t)?;
            let p = pl(cx);
            if p.clip(id).is_some_and(|c| p.frames_of(&c).0 > 1) {
                p.set_clip_playing(id, true);
            }
            U
        }),
        ("MovieClip.prevFrame", |cx, t, _| step(cx, t, -1)),
        ("MovieClip.nextFrame", |cx, t, _| step(cx, t, 1)),
        ("MovieClip.prevScene", |cx, t, _| step_scene(cx, t, false)),
        ("MovieClip.nextScene", |cx, t, _| step_scene(cx, t, true)),
        // Buttons.
        ("SimpleButton", |cx, t, a| {
            for i in 0..4 {
                if let Some(v) = a.get(i).filter(|v| !v.is_nullish()) {
                    button_set(cx, t, Some(v), i)?;
                }
            }
            if let Some(x) = me(cx, t).ok().and_then(|id| pl(cx).a3m(id)) {
                x.initialized |= x.by_script;
            }
            U
        }),
        ("SimpleButton.upState", |cx, t, _| button_get(cx, t, 0)),
        ("SimpleButton.upState=", |cx, t, a| button_set(cx, t, a.first(), 0)),
        ("SimpleButton.overState", |cx, t, _| button_get(cx, t, 1)),
        ("SimpleButton.overState=", |cx, t, a| button_set(cx, t, a.first(), 1)),
        ("SimpleButton.downState", |cx, t, _| button_get(cx, t, 2)),
        ("SimpleButton.downState=", |cx, t, a| button_set(cx, t, a.first(), 2)),
        ("SimpleButton.hitTestState", |cx, t, _| button_get(cx, t, 3)),
        ("SimpleButton.hitTestState=", |cx, t, a| button_set(cx, t, a.first(), 3)),
        ("SimpleButton.useHandCursor", |cx, t, _| bool_get(cx, t, |a| !a.no_hand)),
        ("SimpleButton.useHandCursor=", |cx, t, a| bool_set(cx, t, a, |x, v| x.no_hand = !v)),
        ("SimpleButton.enabled", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Bool(pl(cx).tree.get(id).is_some_and(|n| !n.script.disabled)))
        }),
        ("SimpleButton.enabled=", |cx, t, a| {
            let id = me(cx, t)?;
            let v = cx.boolean(a, 0, true);
            if let Some(n) = pl(cx).tree.get_mut(id) {
                n.script.disabled = !v;
            }
            U
        }),
        ("MovieClip.enabled", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Bool(pl(cx).tree.get(id).is_some_and(|n| !n.script.disabled)))
        }),
        ("MovieClip.enabled=", |cx, t, a| {
            let id = me(cx, t)?;
            let v = cx.boolean(a, 0, true);
            if let Some(n) = pl(cx).tree.get_mut(id) {
                n.script.disabled = !v;
            }
            U
        }),
        // Bitmaps.
        ("Bitmap", |cx, t, a| {
            let id = me(cx, t)?;
            let v = a.first().cloned().unwrap_or(Value::Null);
            if v.is_nullish() {
                // A class linked to a picture shows that.
                if let Some(NodeKind::Bitmap(ch)) = pl(cx).tree.get(id).map(|n| n.kind) {
                    if ch != NO_BITMAP && pl(cx).a3(id).is_some_and(|x| x.bitmap.is_none()) {
                        let b = bitmap::from_library(cx, ch)?;
                        set_bitmap(cx, id, &b);
                    }
                }
            } else {
                set_bitmap(cx, id, &v);
            }
            if cx.boolean(a, 2, false) {
                smooth(cx, id, true);
            }
            U
        }),
        ("Bitmap.bitmapData", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(pl(cx).a3(id).and_then(|a| a.bitmap).into())
        }),
        ("Bitmap.bitmapData=", |cx, t, a| {
            let id = me(cx, t)?;
            let v = a.first().cloned().unwrap_or(Value::Null);
            let on = is_smooth(cx, id);
            set_bitmap(cx, id, &v);
            if on {
                smooth(cx, id, true);
            }
            U
        }),
        ("Bitmap.smoothing", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(Value::Bool(is_smooth(cx, id)))
        }),
        ("Bitmap.smoothing=", |cx, t, a| {
            let id = me(cx, t)?;
            let v = cx.boolean(a, 0, false);
            smooth(cx, id, v);
            U
        }),
        ("StaticText.text", |_, _, _| Ok("".into())),
        // The stage.
        ("Stage.stageWidth", |cx, _, _| Ok(Value::Int(Avm1Host::stage_size(pl(cx)).0 as i32))),
        ("Stage.stageWidth=", |_, _, _| U),
        ("Stage.stageHeight", |cx, _, _| Ok(Value::Int(Avm1Host::stage_size(pl(cx)).1 as i32))),
        ("Stage.stageHeight=", |_, _, _| U),
        ("Stage.fullScreenWidth", |cx, _, _| Ok(Value::Uint(Avm1Host::stage_size(pl(cx)).0 as u32))),
        ("Stage.fullScreenHeight", |cx, _, _| Ok(Value::Uint(Avm1Host::stage_size(pl(cx)).1 as u32))),
        ("Stage.contentsScaleFactor", |_, _, _| Ok(1.0.into())),
        ("Stage.browserZoomFactor", |_, _, _| Ok(1.0.into())),
        ("Stage.frameRate", |cx, _, _| {
            let s = st(cx);
            Ok(Value::Number(s.frame_rate.unwrap_or(s.swfs[0].fps)))
        }),
        ("Stage.frameRate=", |cx, _, a| {
            let v = cx.num(a, 0, 24.0)?;
            if v.is_finite() {
                st(cx).frame_rate = Some(v.clamp(0.01, 1000.0));
            }
            U
        }),
        ("Stage.scaleMode", |cx, _, _| Ok(st(cx).scale_mode.as_str().into())),
        ("Stage.scaleMode=", |cx, _, a| {
            let s = cx.string(a, 0, "")?.to_string();
            match ["showAll", "noBorder", "noScale", "exactFit"].iter().find(|m| m.eq_ignore_ascii_case(&s)) {
                Some(m) => st(cx).scale_mode = m.to_string(),
                None => return Err(cx.arg_error(2008, "Parameter scaleMode must be one of the accepted values.")),
            }
            U
        }),
        ("Stage.align", |cx, _, _| Ok(st(cx).align.as_str().into())),
        ("Stage.align=", |cx, _, a| {
            let s = cx.string(a, 0, "")?.to_string().to_uppercase();
            st(cx).align = "TBLR".chars().filter(|c| s.contains(*c)).collect();
            U
        }),
        ("Stage.quality", |cx, _, _| {
            Ok(match pl(cx).config.quality {
                crate::Quality::Low => "LOW",
                crate::Quality::Medium => "MEDIUM",
                crate::Quality::High => "HIGH",
            }
            .into())
        }),
        ("Stage.quality=", |_, _, _| U),
        ("Stage.displayState", |_, _, _| Ok("normal".into())),
        ("Stage.displayState=", |_, _, _| U),
        ("Stage.color", |cx, _, _| {
            let c = pl(cx).background;
            Ok(Value::Uint((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32))
        }),
        ("Stage.color=", |_, _, _| U),
        ("Stage.focus", |cx, _, _| {
            let p = pl(cx);
            let f = p.focused_field().or(p.as3.as_ref().and_then(|s| s.focus));
            Ok(f.and_then(|f| p.obj(f)).into())
        }),
        ("Stage.focus=", |cx, _, a| {
            let n = a.first().and_then(|v| node_of(cx, v));
            super::input::set_focus(cx, n);
            U
        }),
        ("Stage.invalidate", |cx, _, _| {
            st(cx).render_asked = true;
            U
        }),
        ("Stage.allowsFullScreen", |_, _, _| Ok(false.into())),
        ("Stage.colorCorrectionSupport", |_, _, _| Ok("unsupported".into())),
        ("Stage.softKeyboardRect", |cx, _, _| geom::rect(cx, 0.0, 0.0, 0.0, 0.0)),
    ],
    allocs: &[("DisplayObject", alloc)],
};

/// A text field's place is its box's corner, not its origin.
fn corner(n: &Node) -> (f32, f32) {
    n.text.as_ref().map_or((0.0, 0.0), |t| (t.bounds.x0, t.bounds.y0))
}

fn set_pos(cx: &mut Cx, t: &Value, a: &[Value], x: bool) -> Res<Value> {
    let id = me(cx, t)?;
    let v = (cx.num(a, 0, 0.0)? * 20.0) as i32 as f32;
    let p = pl(cx);
    let Some(n) = p.tree.get_mut(id) else {
        return U;
    };
    n.script.transformed = true;
    let c = corner(n);
    let v = v - if x { c.0 } else { c.1 };
    let m = if x { &mut n.matrix.tx } else { &mut n.matrix.ty };
    if *m != v {
        *m = v;
        p.tree.mark_dirty(id);
    }
    U
}

fn convert(cx: &mut Cx, t: &Value, a: &[Value], out: bool) -> Res<Value> {
    let id = me(cx, t)?;
    let Some((x, y)) = a.first().and_then(|v| geom::read_point(cx, v)) else {
        return Err(cx.null_param("point"));
    };
    let m = pl(cx).world_matrix(id);
    let m = if out { m } else { m.invert().unwrap_or_default() };
    // Doubles, so positions far off keep their pixels.
    let (a, b, c, d) = (m.a as f64, m.b as f64, m.c as f64, m.d as f64);
    let (px, py) = (x * 20.0, y * 20.0);
    let q = |v: f64| v.round() / 20.0;
    geom::point(cx, q(a * px + c * py + m.tx as f64), q(b * px + d * py + m.ty as f64))
}

fn graphics(cx: &mut Cx, t: &Value, _: &[Value]) -> Res<Value> {
    let id = me(cx, t)?;
    if let Some(g) = pl(cx).a3(id).and_then(|a| a.graphics) {
        return Ok(Value::Obj(g));
    }
    let c = cx.avm.native_class("Graphics");
    let o = cx.allocate(c)?;
    cx.set_slot(&o, 0, t.clone());
    if let Some(a) = pl(cx).a3m(id) {
        a.graphics = o.obj();
    }
    Ok(o)
}

fn swap(p: &mut Player, id: NodeId, i: usize, j: usize) {
    if let Some(l) = p.tree.get_mut(id).and_then(|n| n.list.as_mut()) {
        if i < l.len() && j < l.len() {
            l.swap(i, j);
        }
    }
    p.tree.mark_dirty(id);
}

/// The leaves at a point (twips on the stage), back to front.
pub fn under(cx: &mut Cx, id: NodeId, x: f32, y: f32, out: &mut Vec<NodeId>) {
    let p = pl(cx);
    let Some(n) = p.tree.get(id) else {
        return;
    };
    let Some(inv) = p.world_matrix(id).invert() else {
        return;
    };
    let (lx, ly) = inv.apply(x, y);
    if matches!(n.kind, NodeKind::Clip(_) | NodeKind::Button(_)) {
        let own = match n.script.drawing.as_deref() {
            Some(d) => crate::hit::shape_hit(&d.current(), lx, ly),
            None => false,
        };
        if own {
            out.push(id);
        }
        for k in kids(cx, id) {
            under(cx, k, x, y, out);
        }
    } else if crate::hit::local_hit(&p.tree, &p.library, id, lx, ly, false) {
        out.push(id);
    }
}

fn step(cx: &mut Cx, t: &Value, d: i32) -> Res<Value> {
    let id = me(cx, t)?;
    let f = cur(cx, id) as i32 + d;
    let p = pl(cx);
    let total = p.clip(id).map_or(1, |c| p.frames_of(&c).0);
    if f >= 1 && f <= total as i32 {
        frame::goto(cx, id, f as u16, false);
    }
    U
}

fn step_scene(cx: &mut Cx, t: &Value, next: bool) -> Res<Value> {
    let id = me(cx, t)?;
    let f = cur(cx, id);
    let now = scene_at(cx, id, f).0;
    let l = scenes(cx, id);
    let s = if next { l.iter().find(|s| s.0 > now) } else { l.iter().rev().find(|s| s.0 < now) };
    if let Some(s) = s {
        frame::goto(cx, id, s.0, true);
    }
    U
}

/// Shows a BitmapData in a Bitmap's node.
pub fn set_bitmap(cx: &mut Cx, id: NodeId, v: &Value) {
    let ch = bitmap::id_of(cx, v);
    let o: Option<ObjRef> = v.obj().filter(|_| ch.is_some());
    let p = pl(cx);
    if let Some(n) = p.tree.get_mut(id) {
        n.kind = NodeKind::Bitmap(ch.unwrap_or(NO_BITMAP));
    }
    if let Some(a) = p.a3m(id) {
        a.bitmap = o;
    }
    p.tree.mark_dirty(id);
}

fn is_smooth(cx: &mut Cx, id: NodeId) -> bool {
    let p = pl(cx);
    let ch = p.tree.get(id).map_or(NO_BITMAP, |n| n.kind.character());
    p.smooth_bitmaps.contains(&ch)
}

fn smooth(cx: &mut Cx, id: NodeId, v: bool) {
    let p = pl(cx);
    let ch = p.tree.get(id).map_or(NO_BITMAP, |n| n.kind.character());
    if ch != NO_BITMAP {
        if v {
            p.smooth_bitmaps.insert(ch);
        } else {
            p.smooth_bitmaps.remove(&ch);
        }
    }
    p.tree.mark_dirty(id);
}

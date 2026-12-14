//! The AS3 frame cycle: timelines move on, new children are constructed,
//! frame scripts run, with a broadcast event after each step. The order,
//! and what a goto does in the middle of it, follow Ruffle's
//! `frame_lifecycle` and `MovieClip` (read as a reference).

use std::rc::Rc;

use flint_avm2::{Cx, ObjRef, Value};

use super::{Phase, pl, report, run_tags, st};
use crate::avm::EMPTY_SPRITE;
use crate::display::{ClipState, Node, NodeId, NodeKind};
use crate::frame::{apply_state, tl_depth};
use crate::geom::{ColorTransform, Matrix};
use crate::library::{Character, CharacterId, sibling};
use crate::timeline::{Depth, PlaceState, Placement};
use crate::Player;

fn kids(cx: &mut Cx, id: NodeId) -> Vec<NodeId> {
    pl(cx).tree.children(id).collect()
}

/// One whole frame.
pub fn run(cx: &mut Cx) {
    let stage = st(cx).stage;
    st(cx).phase = Phase::Enter;
    for o in orphans(cx) {
        enter_frame(cx, o);
    }
    for k in kids(cx, stage).into_iter().rev() {
        enter_frame(cx, k);
    }
    super::events::broadcast(cx, 0);

    st(cx).phase = Phase::Construct;
    for o in orphans(cx) {
        construct_frame(cx, o);
    }
    for k in kids(cx, stage) {
        construct_frame(cx, k);
    }
    super::events::broadcast(cx, 1);

    st(cx).phase = Phase::Scripts;
    for o in orphans(cx) {
        frame_scripts(cx, o);
    }
    for k in kids(cx, stage) {
        frame_scripts(cx, k);
    }
    // Scripts added while the scripts ran, for the frame they are on.
    for _ in 0..1000 {
        let s = st(cx);
        if s.cleanup.is_empty() {
            break;
        }
        let c = s.cleanup.remove(0);
        let frame = pl(cx).clip(c).map_or(0, |k| k.frame);
        if let Some(a) = pl(cx).a3m(c) {
            a.pending = true;
            a.queued_frame = frame;
            a.last_frame = 0;
        }
        local_scripts(cx, c);
    }

    st(cx).phase = Phase::Exit;
    super::events::broadcast(cx, 2);
    st(cx).phase = Phase::Idle;
}

fn orphans(cx: &mut Cx) -> Vec<NodeId> {
    let p = pl(cx);
    let tree = &p.tree;
    let s = p.as3.as_mut().expect("as3");
    s.orphans.retain(|o| tree.get(*o).is_some_and(|n| n.parent.is_none()));
    s.orphans.clone()
}

/// A goto from a script outside its own frame: the rest of a frame for the
/// whole stage, before the script goes on.
fn inner_frame(cx: &mut Cx, id: NodeId) {
    if pl(cx).swf_version_of(id) <= 9 {
        if let Some(a) = pl(cx).a3m(id) {
            a.skip_next = true;
        }
        return;
    }
    let stage = st(cx).stage;
    let old = st(cx).phase;
    for c in std::mem::take(&mut st(cx).cleanup) {
        if let Some(a) = pl(cx).a3m(c) {
            a.last_frame = 0;
        }
    }
    st(cx).phase = Phase::Construct;
    for o in orphans(cx) {
        construct_frame(cx, o);
    }
    for k in kids(cx, stage) {
        construct_frame(cx, k);
    }
    super::events::broadcast(cx, 1);
    st(cx).phase = Phase::Scripts;
    for k in kids(cx, stage) {
        frame_scripts(cx, k);
    }
    for o in orphans(cx) {
        frame_scripts(cx, o);
    }
    st(cx).phase = Phase::Exit;
    super::events::broadcast(cx, 2);
    st(cx).phase = old;
}

impl Player {
    /// (frames, frames loaded) of a timeline.
    pub(crate) fn frames_of(&self, c: &ClipState) -> (u16, u16) {
        let total = self.frame_count_of(c);
        if c.sprite == 0 {
            (total, if self.complete { total } else { self.root.timeline.frames_loaded() })
        } else if c.sprite & 0xFFFF == 0 {
            let movie = self.as3.as_ref().and_then(|s| s.swfs.get((c.sprite >> 16) as usize));
            let loaded = if movie.is_some_and(|m| m.stream.is_some() || m.bytes.is_none()) {
                self.sprite_with(c.sprite, |s| s.timeline.frames_loaded()).unwrap_or(0)
            } else {
                total
            };
            (total, loaded)
        } else {
            (total, total)
        }
    }

    fn set_frame(&mut self, id: NodeId, frame: u16) {
        let Some(n) = self.tree.get_mut(id) else {
            return;
        };
        if let NodeKind::Clip(c) = &mut n.kind {
            let moved = c.frame != frame;
            c.frame = frame;
            // Coming back to a frame runs its script again.
            if let Some(a) = n.script.as3.as_deref_mut().filter(|_| moved) {
                a.last_frame = 0;
            }
        }
    }

    pub(crate) fn set_clip_playing(&mut self, id: NodeId, playing: bool) {
        if let Some(NodeKind::Clip(c)) = self.tree.get_mut(id).map(|n| &mut n.kind) {
            c.playing = playing;
        }
    }

    /// A node for a character, on no list yet.
    pub(crate) fn make_node(&mut self, ch: CharacterId, state: &PlaceState, start: u16) -> Option<NodeId> {
        let kind = match self.library.get(ch)? {
            Character::Shape(_) => NodeKind::Shape(ch),
            Character::Morph(_) => NodeKind::Morph(ch),
            Character::Bitmap(_) => NodeKind::Bitmap(ch),
            Character::Text(_) => NodeKind::Text(ch),
            Character::Sprite(_) => NodeKind::Clip(ClipState { sprite: ch, frame: 0, playing: true }),
            Character::Button(_) => NodeKind::Button(ch),
            Character::EditText(_) => NodeKind::EditText(ch),
            _ => return None,
        };
        let mut n = Node::new(kind, 0);
        if let Some(Character::EditText(def)) = self.library.get(ch) {
            n.text = Some(Box::new(crate::text::TextField::from_def(def, &self.library)));
        }
        apply_state(&mut n, state, true);
        n.place_frame = start;
        if matches!(kind, NodeKind::Clip(_) | NodeKind::Button(_)) {
            n.list = Some(Vec::new());
        }
        n.script.as3 = Some(Box::default());
        let id = self.tree.add_orphan(n);
        self.ctx().request_images(kind, ch);
        Some(id)
    }
}

/// Moves a clip and what is under it one frame on. Placed children are
/// made here; their constructors run in `construct_frame`.
pub fn enter_frame(cx: &mut Cx, id: NodeId) {
    let p = pl(cx);
    let Some(n) = p.tree.get(id) else {
        return;
    };
    let kind = n.kind;
    if !matches!(kind, NodeKind::Clip(_) | NodeKind::Button(_)) {
        return;
    }
    let skip = n.script.as3.as_ref().is_some_and(|a| a.skip_next);
    if n.script.as3.as_ref().is_some_and(|a| a.legacy) {
        if skip {
            if let Some(a) = p.a3m(id) {
                a.skip_next = false;
            }
        } else {
            super::legacy::frame(p, id);
        }
        return;
    }
    let list: Vec<NodeId> = match kind {
        NodeKind::Button(_) => n.script.as3.as_ref().map_or(Vec::new(), |a| a.states.iter().flatten().copied().collect()),
        _ => n.kids().rev().collect(),
    };
    for k in list {
        if skip {
            if let Some(a) = pl(cx).a3m(k) {
                a.skip_next = true;
            }
        }
        enter_frame(cx, k);
    }
    let p = pl(cx);
    if skip {
        if let Some(a) = p.a3m(id) {
            a.skip_next = false;
        }
        return;
    }
    if p.clip(id).is_some_and(|c| c.playing) {
        advance(cx, id);
    }
}

fn advance(cx: &mut Cx, id: NodeId) {
    let p = pl(cx);
    let Some(c) = p.clip(id) else {
        return;
    };
    let (total, loaded) = p.frames_of(&c);
    if c.frame < total {
        let f = c.frame + 1;
        if f > loaded {
            return;
        }
        if c.sprite & 0xFFFF == 0 {
            run_tags(cx, (c.sprite >> 16) as usize, f);
        }
        let p = pl(cx);
        p.set_frame(id, f);
        let todo: Vec<(Depth, Option<Placement>)> = p
            .sprite_with(c.sprite, |s| s.timeline.changes_at(f).iter().map(|d| (*d, s.timeline.placement_at(*d, f))).collect())
            .unwrap_or_default();
        for (d, pl) in todo {
            place(cx, id, d, pl, |start| start == f);
        }
        sounds(pl(cx), id, c.sprite, f);
    } else if total > 1 {
        run_goto(cx, id, 1, true);
    } else {
        p.set_clip_playing(id, false);
    }
}

fn sounds(p: &mut Player, id: NodeId, sprite: CharacterId, f: u16) {
    let mut out = std::mem::take(&mut p.audio.cmds);
    p.sprite_with(sprite, |s| crate::frame::Ctx::frame_sounds(&mut out, s, id, f));
    p.audio.cmds = out;
}

/// Brings one depth of a clip to what the timeline has there. `create`
/// says whether an instance whose span starts at a frame is to be made.
fn place(cx: &mut Cx, id: NodeId, d: Depth, want: Option<Placement>, create: impl Fn(u16) -> bool) {
    let p = pl(cx);
    let depth = tl_depth(d);
    let old = p.tree.child_at(id, depth);
    let by_timeline = old.and_then(|o| p.tree.get(o)).is_some_and(|n| n.placed_by_timeline);
    match want {
        None => {
            if let Some(o) = old {
                if by_timeline {
                    remove_child(cx, o);
                } else if let Some(n) = p.tree.get_mut(id) {
                    n.children.remove(&depth);
                }
            }
        }
        Some(w) => {
            if let Some(o) = old {
                if by_timeline && p.tree.get(o).is_some_and(|n| n.place_frame == w.start) {
                    p.ctx().update(o, &w);
                    return;
                }
            }
            if !create(w.start) {
                return;
            }
            let mut at = old.and_then(|o| position(p, id, o));
            if let Some(o) = old {
                if by_timeline {
                    remove_child(cx, o);
                } else {
                    at = at.map(|a| a + 1);
                }
            }
            create_child(cx, id, depth, &w, at);
        }
    }
}

pub fn position(p: &Player, parent: NodeId, child: NodeId) -> Option<usize> {
    p.tree.get(parent)?.list.as_ref()?.iter().position(|c| *c == child)
}

fn create_child(cx: &mut Cx, parent: NodeId, depth: i32, w: &Placement, at: Option<usize>) {
    let p = pl(cx);
    let manual = p.obj(parent).is_none();
    let Some(id) = p.make_node(w.character, &w.state, w.start) else {
        return;
    };
    if let Some(n) = p.tree.get_mut(id) {
        n.depth = depth;
        n.placed_by_timeline = true;
    }
    if let Some(a) = p.a3m(id) {
        a.manual = manual;
    }
    let at = at.unwrap_or_else(|| {
        let Some(n) = p.tree.get(parent) else {
            return 0;
        };
        // Before the child at the next depth up.
        let next = n.children.range(depth + 1..).next().map(|x| *x.1);
        next.and_then(|x| position(p, parent, x)).unwrap_or(n.list.as_ref().map_or(0, |l| l.len()))
    });
    if let Some(n) = p.tree.get_mut(parent) {
        n.children.insert(depth, id);
    }
    p.tree.link(parent, id, at);
    enter_frame(cx, id);
}

/// Takes a child off its parent, with the events that go with it.
pub fn remove_child(cx: &mut Cx, id: NodeId) {
    super::events::removed(cx, id);
    detach(cx, id);
}

pub fn detach(cx: &mut Cx, id: NodeId) {
    let p = pl(cx);
    let Some(n) = p.tree.get(id) else {
        return;
    };
    let clip = matches!(n.kind, NodeKind::Clip(_));
    let has = n.script.as3.as_ref().is_some_and(|a| a.obj.is_some());
    let leaf = !has && n.kids().next().is_none();
    p.tree.unlink(id);
    if leaf {
        p.tree.free_one(id);
        return;
    }
    let s = p.as3.as_mut().expect("as3");
    s.detached += 1;
    if clip && has && !s.orphans.contains(&id) {
        s.orphans.push(id);
    }
}

// Gotos.

/// `gotoAndPlay` and the like.
pub fn goto(cx: &mut Cx, id: NodeId, frame: u16, play: bool) {
    let frame = frame.max(1);
    let p = pl(cx);
    let Some(c) = p.clip(id) else {
        return;
    };
    let old = p.swf_version_of(id) <= 9;
    let Some(a) = p.a3m(id) else {
        return;
    };
    // A frame script's own goto waits for the script to finish.
    if a.executing && !(old && frame == c.frame) {
        a.goto = Some((frame, play));
        if old && a.scripts.iter().any(|s| s.0 == frame) {
            st(cx).cleanup.push(id);
        }
        return;
    }
    goto_now(cx, id, frame, play);
}

fn goto_now(cx: &mut Cx, id: NodeId, frame: u16, play: bool) {
    let p = pl(cx);
    p.set_clip_playing(id, play);
    if p.clip(id).is_some_and(|c| c.frame != frame) {
        run_goto(cx, id, frame, false);
    } else {
        if let Some(a) = p.a3m(id) {
            a.goto = None;
        }
        inner_frame(cx, id);
    }
}

fn run_goto(cx: &mut Cx, id: NodeId, frame: u16, implicit: bool) {
    let p = pl(cx);
    let Some(c) = p.clip(id) else {
        return;
    };
    if let Some(a) = p.a3m(id) {
        a.skip_next = false;
    }
    let (_, loaded) = p.frames_of(&c);
    let target = frame.min(loaded).max(1);
    if c.sprite & 0xFFFF == 0 {
        run_tags(cx, (c.sprite >> 16) as usize, target);
    }
    let rewind = frame <= c.frame;
    let p = pl(cx);
    p.set_frame(id, target);
    let want: Vec<(Depth, Placement)> = p.sprite_with(c.sprite, |s| s.timeline.state_at(target).collect()).unwrap_or_default();
    let here: Vec<(i32, NodeId)> = p.tree.get(id).map(|n| n.children.iter().map(|(d, c)| (*d, *c)).collect()).unwrap_or_default();
    for (d, k) in here {
        let p = pl(cx);
        let Some(n) = p.tree.get(k) else {
            continue;
        };
        if !n.placed_by_timeline {
            if rewind {
                if let Some(n) = p.tree.get_mut(id) {
                    n.children.remove(&d);
                }
            }
            continue;
        }
        let w = want.iter().find(|w| tl_depth(w.0) == d);
        let keep = match w {
            None => false,
            Some((_, w)) if w.start == n.place_frame => true,
            // Placed later, but the same thing stood here before it.
            Some((_, w)) if rewind && w.character == n.kind.character() && w.state.ratio == n.ratio => {
                let start = w.start;
                if let Some(n) = p.tree.get_mut(k) {
                    n.place_frame = start;
                }
                true
            }
            _ => false,
        };
        // One that gives way to another is taken off as that is made.
        if !keep && w.is_none() {
            remove_child(cx, k);
        }
    }
    let from = c.frame;
    let (before, now): (Vec<_>, Vec<_>) = want.into_iter().partition(|w| w.1.start < target);
    for (d, w) in before {
        place(cx, id, d, Some(w), |s| rewind || s > from);
    }
    if target != from {
        sounds(pl(cx), id, c.sprite, target);
    }
    for (d, w) in now {
        place(cx, id, d, Some(w), |s| rewind || s > from);
    }
    if !implicit {
        inner_frame(cx, id);
    }
}

// Frame scripts.

pub fn add_frame_script(cx: &mut Cx, id: NodeId, frame: u16, f: Option<ObjRef>) {
    let p = pl(cx);
    let now = p.clip(id).map_or(0, |c| c.frame);
    let Some(a) = p.a3m(id) else {
        return;
    };
    a.scripts.retain(|s| s.0 != frame);
    let Some(f) = f else {
        return;
    };
    a.scripts.push((frame, f));
    if frame == now {
        if st(cx).phase == Phase::Scripts {
            st(cx).cleanup.push(id);
        } else if let Some(a) = pl(cx).a3m(id) {
            a.last_frame = 0;
            a.pending = true;
            a.queued_frame = now;
        }
    }
}

impl Player {
    /// Constructing this node and running its frame script would do nothing
    /// until something about it changes (its children aside).
    fn settled(&self, id: NodeId) -> bool {
        let Some(n) = self.tree.get(id) else {
            return true;
        };
        let a = n.script.as3.as_deref();
        let has = a.is_some_and(|a| a.obj.is_some());
        if a.is_some_and(|a| a.legacy) {
            return has;
        }
        match n.kind {
            NodeKind::Clip(c) => a.is_some_and(|a| {
                has && c.frame != 0
                    && (a.initialized || !a.by_script)
                    && !a.constructing
                    && !a.executing
                    && a.goto.is_none()
                    && (a.last_frame == c.frame || !a.scripts.iter().any(|s| s.0 == c.frame))
            }),
            NodeKind::Button(_) | NodeKind::EditText(_) => has,
            NodeKind::Shape(_) | NodeKind::Morph(_) | NodeKind::Bitmap(_) | NodeKind::Text(_) => has || n.name.is_none(),
        }
    }

    fn unsettled(&self, id: NodeId) -> bool {
        self.tree.get(id).is_some_and(|n| n.unsettled)
    }

    fn states_of(&self, id: NodeId) -> impl Iterator<Item = NodeId> + use<> {
        self.a3(id).map(|a| a.states).unwrap_or_default().into_iter().flatten()
    }

    /// Settles a button's hidden state, whose scripts do not run.
    fn settle_hidden(&mut self, id: NodeId) -> bool {
        if !self.unsettled(id) {
            return true;
        }
        let under: Vec<NodeId> = self.tree.children(id).chain(self.states_of(id)).collect();
        let mut ok = self.settled(id);
        for k in under {
            ok &= self.settle_hidden(k);
        }
        if let Some(n) = self.tree.get_quietly(id) {
            n.unsettled = !ok;
        }
        ok
    }
}

/// Runs the scripts waiting in a node and under it, and settles what has
/// nothing left to do.
fn frame_scripts(cx: &mut Cx, id: NodeId) {
    let Some(n) = pl(cx).tree.get_quietly(id) else {
        return;
    };
    if !n.unsettled {
        return;
    }
    // Cleared first: a script that changes something in here sets it again.
    n.unsettled = false;
    let legacy = n.script.as3.as_ref().is_some_and(|a| a.legacy);
    let kind = n.kind;
    let mut ok = true;
    if !legacy && matches!(kind, NodeKind::Clip(_) | NodeKind::Button(_)) {
        if matches!(kind, NodeKind::Clip(_)) {
            local_scripts(cx, id);
        }
        for k in kids(cx, id) {
            frame_scripts(cx, k);
        }
        let p = pl(cx);
        for s in p.states_of(id) {
            if p.tree.get(s).is_some_and(|n| n.parent.is_none()) {
                p.settle_hidden(s);
            }
            ok &= !p.unsettled(s);
        }
        ok &= !p.tree.children(id).any(|k| p.unsettled(k));
    }
    let p = pl(cx);
    if !ok || !p.settled(id) {
        p.tree.unsettle(id);
    }
}

fn local_scripts(cx: &mut Cx, id: NodeId) {
    let Some(a) = pl(cx).a3(id) else {
        return;
    };
    if let (Some(obj), true, false) = (a.obj, a.pending, a.executing) {
        let frame = a.queued_frame;
        if a.last_frame != frame {
            if let Some((_, f)) = a.scripts.iter().find(|s| s.0 == frame).copied() {
                if let Some(a) = pl(cx).a3m(id) {
                    a.last_frame = frame;
                    a.pending = false;
                    a.executing = true;
                }
                cx.arm();
                let r = super::rooted(cx, &[&Value::Obj(obj), &Value::Obj(f)], |cx| cx.call_value(&Value::Obj(f), &Value::Obj(obj), &[]));
                if let Err(e) = r {
                    report(cx, &e);
                }
                if let Some(a) = pl(cx).a3m(id) {
                    a.executing = false;
                }
            }
        }
    }
    let p = pl(cx);
    if !p.a3(id).is_some_and(|a| !a.executing && a.goto.is_some()) {
        return;
    }
    if let Some((f, play)) = p.a3m(id).and_then(|a| a.goto.take()) {
        let old = p.swf_version_of(id) <= 9;
        goto_now(cx, id, f, play);
        if old {
            construct_frame(cx, id);
        }
    }
}

// Construction.

/// Constructs what was placed, and notes the frame scripts to run.
pub fn construct_frame(cx: &mut Cx, id: NodeId) {
    let Some(n) = pl(cx).tree.get(id).filter(|n| n.unsettled) else {
        return;
    };
    let has = n.script.as3.as_ref().is_some_and(|a| a.obj.is_some());
    if n.script.as3.as_ref().is_some_and(|a| a.legacy) {
        if !has {
            construct(cx, id);
        }
        return;
    }
    match n.kind {
        NodeKind::Clip(c) => {
            let a = n.script.as3.as_deref();
            let ready = a.is_none_or(|a| a.initialized || !a.by_script);
            let constructing = a.is_some_and(|a| a.constructing);
            if c.frame == 0 {
                return;
            }
            if !has {
                construct(cx, id);
            } else if ready {
                for k in kids(cx, id) {
                    if pl(cx).obj(k).is_none() && (constructing || pl(cx).a3(k).is_some_and(|k| k.manual)) {
                        continue;
                    }
                    construct_frame(cx, k);
                }
            }
            let p = pl(cx);
            if p.as3.as_ref().is_some_and(|s| s.phase == Phase::Construct) {
                let f = p.clip(id).map_or(0, |c| c.frame);
                if let Some(a) = p.a3m(id) {
                    a.pending = a.scripts.iter().any(|s| s.0 == f);
                    a.queued_frame = f;
                }
            }
        }
        NodeKind::EditText(_) if !has => construct(cx, id),
        NodeKind::Button(_) => {
            if has {
                let states = pl(cx).a3(id).map(|a| a.states).unwrap_or_default();
                for s in states.into_iter().flatten() {
                    construct_frame(cx, s);
                }
            } else {
                construct_button(cx, id);
            }
        }
        NodeKind::Shape(_) | NodeKind::Morph(_) | NodeKind::Bitmap(_) | NodeKind::Text(_) if !has && n.name.is_some() => construct(cx, id),
        _ => {}
    }
}

/// The class of a node a timeline placed.
pub fn class_for(cx: &mut Cx, id: NodeId) -> flint_avm2::ClassId {
    let p = pl(cx);
    if p.a3(id).is_some_and(|a| a.legacy) {
        return cx.avm.native_class("AVM1Movie");
    }
    let kind = p.tree.get(id).map(|n| n.kind).unwrap_or(NodeKind::Shape(0));
    if let Some(c) = p.as3.as_ref().and_then(|s| s.classes.get(&kind.character())).copied() {
        let want = match kind {
            NodeKind::Clip(_) => "Sprite",
            NodeKind::Button(_) => "SimpleButton",
            NodeKind::EditText(_) => "TextField",
            NodeKind::Bitmap(_) => "Bitmap",
            _ => "DisplayObject",
        };
        let want = cx.avm.native_class(want);
        if cx.avm.is_subclass(c, want) {
            return c;
        }
    }
    cx.avm.native_class(match kind {
        NodeKind::Clip(_) => "MovieClip",
        NodeKind::Button(_) => "SimpleButton",
        NodeKind::EditText(_) => "TextField",
        NodeKind::Bitmap(_) => "Bitmap",
        NodeKind::Morph(_) => "MorphShape",
        NodeKind::Text(_) => "StaticText",
        NodeKind::Shape(_) => "Shape",
    })
}

/// Makes a placed node's object, its constructor not yet run.
pub fn object_for(cx: &mut Cx, id: NodeId) -> Option<Value> {
    if let Some(o) = pl(cx).obj(id) {
        return Some(Value::Obj(o));
    }
    let c = class_for(cx, id);
    let p = pl(cx);
    let counter = &mut p.instances;
    if let Some(n) = p.tree.get_mut(id) {
        if n.name.is_none() {
            *counter += 1;
            n.name = Some(format!("instance{counter}"));
        }
    }
    st(cx).adopt = Some(id);
    let r = cx.allocate(c);
    st(cx).adopt = None;
    match r {
        Ok(v) => Some(v),
        Err(e) => {
            report(cx, &e);
            None
        }
    }
}

fn construct(cx: &mut Cx, id: NodeId) {
    let named = pl(cx).tree.get(id).is_some_and(|n| n.name.is_some());
    let Some(v) = object_for(cx, id) else {
        return;
    };
    run_ctor(cx, &v);
    finish(cx, id, &v, named, true);
}

fn run_ctor(cx: &mut Cx, v: &Value) {
    let c = cx.avm.class_of(v);
    cx.arm();
    if let Err(e) = super::rooted(cx, &[v], |cx| cx.run_ctor(c, v, &[])) {
        report(cx, &e);
    }
}

/// After the constructor: events, the parent's variable of that name.
fn finish(cx: &mut Cx, id: NodeId, v: &Value, named: bool, events: bool) {
    let p = pl(cx);
    let parent = p.tree.get(id).and_then(|n| n.parent);
    let button = parent.and_then(|q| p.tree.get(q)).is_some_and(|n| matches!(n.kind, NodeKind::Button(_)));
    let by_script = p.a3(id).is_some_and(|a| a.by_script);
    if events && !by_script && !button && parent.is_some() {
        super::events::added(cx, id, v);
    }
    if named {
        bind(cx, id, v);
    }
    let mc = cx.is(v, "MovieClip");
    let p = pl(cx);
    if !mc && p.clip(id).is_some_and(|c| c.sprite & 0xFFFF != 0) {
        p.set_clip_playing(id, false);
    }
    if let Some(a) = p.a3m(id) {
        a.initialized = true;
    }
}

/// Sets the parent's property of the child's name.
fn bind(cx: &mut Cx, id: NodeId, v: &Value) {
    let p = pl(cx);
    let Some(n) = p.tree.get(id) else {
        return;
    };
    let (Some(parent), Some(name)) = (n.parent, n.name.clone()) else {
        return;
    };
    let Some(o) = p.obj(parent) else {
        return;
    };
    let a = cx.avm.names.atom(&name);
    let pn = flint_avm2::props::Pn::public(flint_avm2::props::PKey::Atom(a));
    let class = cx.avm.class_of(&Value::Obj(o));
    // A built-in property of that name is no variable for children.
    if !matches!(cx.find_trait(class, &pn), None | Some(flint_avm2::object::Prop::Slot(_))) {
        return;
    }
    if cx.find_trait(class, &pn).is_none() && cx.avm.class(class).sealed {
        return;
    }
    if let Err(e) = cx.set_pn(&Value::Obj(o), &pn, v.clone(), true) {
        report(cx, &e);
    }
}

/// A button's four states, then the button itself.
fn construct_button(cx: &mut Cx, id: NodeId) {
    let named = pl(cx).tree.get(id).is_some_and(|n| n.name.is_some());
    if !build_states(cx, id) {
        return;
    }
    let Some(v) = object_for(cx, id) else {
        return;
    };
    if named {
        bind(cx, id, &v);
    }
    set_button_state(pl(cx), id, 0);
    run_ctor(cx, &v);
    finish(cx, id, &v, false, true);
}

/// Makes the display objects of a symbol button's four states. False if
/// the node is no button of the library's.
pub fn build_states(cx: &mut Cx, id: NodeId) -> bool {
    use flint_swf::tags::button::*;
    let p = pl(cx);
    let Some(NodeKind::Button(ch)) = p.tree.get(id).map(|n| n.kind) else {
        return false;
    };
    let Some(Character::Button(b)) = p.library.get(ch).cloned() else {
        return false;
    };
    let mut states = [None; 4];
    let flags = [BUTTON_STATE_UP, BUTTON_STATE_OVER, BUTTON_STATE_DOWN, BUTTON_STATE_HIT_TEST];
    for (i, flag) in flags.into_iter().enumerate() {
        let mut made = Vec::new();
        let mut recs: Vec<_> = b.records.iter().filter(|r| r.states & flag != 0).collect();
        recs.sort_by_key(|r| r.depth);
        for r in recs {
            let mut s = PlaceState { matrix: Matrix::from_swf(&r.matrix), ..PlaceState::default() };
            if let Some(c) = &r.color_transform {
                s.cxform = ColorTransform::from_swf(c);
            } else if let Some(c) = b.cxform {
                s.cxform = c;
            }
            if let Some(f) = &r.filters {
                s.filters = Rc::from(f.as_slice());
            }
            if let Some(m) = r.blend_mode {
                s.blend = m;
            }
            let p = pl(cx);
            if let Some(k) = p.make_node(sibling(ch, r.id), &s, 0) {
                if let Some(n) = p.tree.get_mut(k) {
                    n.depth = tl_depth(r.depth);
                }
                made.push(k);
            }
        }
        let one = if made.len() == 1 {
            made[0]
        } else {
            let p = pl(cx);
            let mut n = Node::new(NodeKind::Clip(ClipState { sprite: EMPTY_SPRITE, frame: 1, playing: false }), 0);
            n.list = Some(Vec::new());
            n.script.as3 = Some(Box::default());
            let g = p.tree.add_orphan(n);
            for (i, k) in made.iter().enumerate() {
                p.tree.link(g, *k, i);
            }
            let c = cx.avm.native_class("Sprite");
            st(cx).adopt = Some(g);
            let _ = cx.allocate(c);
            st(cx).adopt = None;
            if let Some(a) = pl(cx).a3m(g) {
                a.initialized = true;
            }
            g
        };
        states[i] = Some(one);
        for k in &made {
            enter_frame(cx, *k);
        }
        let mark = cx.avm.roots.len();
        if made.len() != 1 {
            let obj = pl(cx).obj(one);
            cx.avm.roots.extend(obj);
        }
        for k in made {
            let has = pl(cx).obj(k).is_some();
            if !has {
                if let Some(v) = object_for(cx, k) {
                    run_ctor(cx, &v);
                    finish(cx, k, &v, false, false);
                }
            }
        }
        cx.avm.roots.truncate(mark);
    }
    if let Some(a) = pl(cx).a3m(id) {
        a.states = states;
    }
    for s in states.into_iter().flatten() {
        if let Some(n) = pl(cx).tree.get_mut(s) {
            n.holder = Some(id);
        }
    }
    true
}

/// Shows a button's up (0), over (1) or down (2) state.
pub fn set_button_state(p: &mut Player, id: NodeId, state: usize) {
    let Some(a) = p.a3(id) else {
        return;
    };
    let want = a.states[state];
    let cur = p.tree.children(id).next();
    let flag = [crate::display::BUTTON_UP, crate::display::BUTTON_OVER, crate::display::BUTTON_DOWN][state];
    if let Some(n) = p.tree.get_mut(id) {
        n.script.button_state = flag;
    }
    if cur == want {
        return;
    }
    if let Some(c) = cur {
        p.tree.unlink(c);
    }
    if let Some(w) = want {
        p.tree.unlink(w);
        p.tree.link(id, w, 0);
    }
}

/// The native part of a Sprite's constructor: the children its timeline
/// placed are constructed before the script's part runs.
pub fn construct_children(cx: &mut Cx, id: NodeId) {
    if let Some(a) = pl(cx).a3m(id) {
        a.constructing = true;
    }
    for k in kids(cx, id) {
        construct_frame(cx, k);
    }
    if let Some(a) = pl(cx).a3m(id) {
        a.constructing = false;
    }
}

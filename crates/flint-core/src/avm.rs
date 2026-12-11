//! The player as AVM1's host: display objects by id, their properties,
//! timelines, the drawing API, hit tests, time and the page.

use flint_avm1::{
    Avm1, Avm1Host, BlockRef, Broadcaster, ClipProp, DisplayId, DisplayKind, DrawCmd, FrameRef, HostEvent, Value,
};

use crate::display::{ClipState, NodeId, NodeKind, Xform};
use crate::events::{Drag, Listeners, ScriptEvent};
use crate::frame::{TIMELINE_DEPTH_OFFSET, apply_state};
use crate::geom::{Bounds, Matrix};
use crate::library::{ActionRef, Character};
use crate::timeline::PlaceState;
use crate::{Player, Request};

/// The sprite id of clips made by createEmptyMovieClip (no timeline).
pub const EMPTY_SPRITE: u16 = u16::MAX;

/// Flash's bounds for an empty clip.
const EMPTY_BOUND: f64 = 6710886.35;

pub fn pack(id: NodeId) -> DisplayId {
    ((id.index as u64) << 32) | id.generation as u64
}

pub fn unpack(d: DisplayId) -> NodeId {
    NodeId { index: (d >> 32) as u32, generation: d as u32 }
}

fn block(r: ActionRef) -> BlockRef {
    BlockRef { swf: 0, start: r.start, len: r.len }
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => *n,
        Value::Bool(b) => *b as i32 as f64,
        _ => f64::NAN,
    }
}

/// `_rotation`-style degrees in -180..180.
fn norm_deg(d: f64) -> f64 {
    let mut d = d % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    d
}

fn decompose(m: &Matrix) -> Xform {
    let (a, b, c, d) = (m.a as f64, m.b as f64, m.c as f64, m.d as f64);
    let sx = (a * a + b * b).sqrt();
    let mut sy = (c * c + d * d).sqrt();
    let rot = b.atan2(a);
    let det = a * d - b * c;
    if det < 0.0 {
        sy = -sy;
    }
    let skew = if sy != 0.0 { (-c).atan2(d) - rot } else { 0.0 };
    let skew = if det < 0.0 { (c).atan2(-d) - rot } else { skew };
    Xform { sx, sy, rot, skew }
}

fn compose(x: &Xform, tx: f32, ty: f32) -> Matrix {
    let (sr, cr) = x.rot.sin_cos();
    let (srs, crs) = (x.rot + x.skew).sin_cos();
    Matrix {
        a: (x.sx * cr) as f32,
        b: (x.sx * sr) as f32,
        c: (-x.sy * srs) as f32,
        d: (x.sy * crs) as f32,
        tx,
        ty,
    }
}

impl Player {
    /// Runs every queued script event to completion.
    pub(crate) fn run_scripts(&mut self) {
        if self.script_events.is_empty() {
            return;
        }
        let Some(mut avm) = self.avm.take() else {
            self.script_events.clear();
            return;
        };
        avm.run_queue(self);
        self.report(&mut avm);
        self.avm = Some(avm);
    }

    pub(crate) fn run_timers(&mut self) {
        let Some(mut avm) = self.avm.take() else {
            return;
        };
        avm.run_timers(self);
        avm.run_queue(self);
        self.report(&mut avm);
        self.avm = Some(avm);
    }

    fn report(&mut self, avm: &mut Avm1) {
        for (kind, message) in avm.errors.drain(..) {
            self.requests.push(Request::Error { kind, message });
        }
    }

    pub(crate) fn script_clip_is_button(&mut self, id: NodeId) -> bool {
        match self.avm.as_mut() {
            Some(avm) => avm.clip_is_button(pack(id)),
            None => false,
        }
    }

    /// The live clip a clip's `hitArea` property names.
    pub(crate) fn script_hit_area(&mut self, id: NodeId) -> Option<NodeId> {
        let d = self.avm.as_mut()?.clip_hit_area(pack(id))?;
        let n = unpack(d);
        self.tree.get(n).filter(|n| !n.script.removed).map(|_| n)
    }

    pub(crate) fn collect_garbage(&mut self) {
        if let Some(avm) = self.avm.as_mut() {
            let tree = &self.tree;
            avm.maybe_collect(|d| tree.contains(unpack(d)));
        }
    }

    fn node(&self, d: DisplayId) -> Option<&crate::display::Node> {
        self.tree.get(unpack(d))
    }

    fn xform(&mut self, id: NodeId) -> Xform {
        let Some(n) = self.tree.get_mut(id) else {
            return Xform { sx: 1.0, sy: 1.0, rot: 0.0, skew: 0.0 };
        };
        match n.script.xform {
            Some(x) => x,
            None => {
                let x = decompose(&n.matrix);
                n.script.xform = Some(x);
                x
            }
        }
    }

    fn set_xform(&mut self, id: NodeId, x: Xform) {
        if let Some(n) = self.tree.get_mut(id) {
            n.matrix = compose(&x, n.matrix.tx, n.matrix.ty);
            n.script.xform = Some(x);
            n.script.transformed = true;
        }
        self.tree.mark_dirty(id);
    }

    /// The node's bounds in its own coordinates (twips).
    fn local_bounds(&self, id: NodeId) -> Bounds {
        let mut b = crate::bounds::subtree_bounds(&self.tree, &self.library, id, &Matrix::IDENTITY);
        if let Some(n) = self.tree.get(id) {
            if let Some(d) = &n.script.drawing {
                b = b.union(&d.current().bounds);
            }
        }
        b
    }

    fn frame_count_of(&self, st: &ClipState) -> u16 {
        if st.sprite == 0 {
            self.header.as_ref().map(|h| h.frame_count).unwrap_or(1).max(self.root.timeline.frames_loaded())
        } else {
            match self.library.get(st.sprite) {
                Some(Character::Sprite(s)) => s.frame_count.max(s.timeline.frames_loaded()).max(1),
                _ => 1,
            }
        }
    }

    fn frame_number(&self, id: NodeId, f: &FrameRef) -> Option<u16> {
        match f {
            FrameRef::Number(n) => Some((*n).clamp(1, u16::MAX as u32) as u16),
            FrameRef::Label(l) => self.frame_of_label(id, l).or_else(|| {
                // A number in a string.
                l.trim().parse::<u32>().ok().map(|n| n.clamp(1, u16::MAX as u32) as u16)
            }),
        }
    }

    fn sprite_def(&self, st: &ClipState) -> Option<std::rc::Rc<crate::library::SpriteDef>> {
        match self.library.get(st.sprite) {
            Some(Character::Sprite(s)) => Some(s.clone()),
            _ => None,
        }
    }

    fn drawing_mut(&mut self, id: NodeId) -> Option<&mut crate::drawing::Drawing> {
        let n = self.tree.get_mut(id)?;
        if !matches!(n.kind, NodeKind::Clip(_)) {
            return None;
        }
        Some(n.script.drawing.get_or_insert_with(Default::default))
    }

    fn xorshift(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Instantiates a library character under `parent` for a script
    /// (attachMovie and friends), replacing what is at `depth`.
    fn script_create(&mut self, parent: NodeId, ch: u16, name: &str, depth: i32, symbol: Option<&str>) -> Option<NodeId> {
        if let Some(old) = self.tree.child_at(parent, depth) {
            self.ctx().remove_node(old);
        }
        let mut c = self.ctx();
        let id = c.instantiate(parent, depth, ch, &PlaceState::default(), 0, false, None, symbol.map(Into::into))?;
        if let Some(n) = c.tree.get_mut(id) {
            n.name = Some(name.to_string());
        }
        c.first_frame(id, false);
        Some(id)
    }
}

impl Avm1Host for Player {
    fn take_events(&mut self) -> Vec<HostEvent> {
        let evs = std::mem::take(&mut self.script_events);
        evs.into_iter()
            .map(|e| match e {
                ScriptEvent::Created { node, init, construct } => HostEvent::Created {
                    clip: pack(node),
                    init: init.into_iter().map(block).collect(),
                    construct: construct.into_iter().map(block).collect(),
                },
                ScriptEvent::Init { node, actions } => HostEvent::InitAction { clip: pack(node), block: block(actions) },
                ScriptEvent::Actions { node, actions, unload } => {
                    HostEvent::Blocks { clip: pack(node), blocks: actions.into_iter().map(block).collect(), unload }
                }
                ScriptEvent::Method { node, name, unload } => HostEvent::Method { clip: pack(node), name, args: Vec::new(), unload },
                ScriptEvent::Broadcast { to, name } => HostEvent::Broadcast {
                    to: match to {
                        Listeners::Key => Broadcaster::Key,
                        Listeners::Mouse => Broadcaster::Mouse,
                        Listeners::Stage => Broadcaster::Stage,
                    },
                    name,
                    args: Vec::new(),
                },
            })
            .collect()
    }

    fn root_clip(&self) -> DisplayId {
        pack(self.tree.root())
    }

    fn alive(&self, d: DisplayId) -> bool {
        self.tree.contains(unpack(d))
    }

    fn parent(&self, d: DisplayId) -> Option<DisplayId> {
        self.node(d)?.parent.map(pack)
    }

    fn child_by_name(&self, d: DisplayId, name: &str, case_sensitive: bool) -> Option<DisplayId> {
        let n = self.node(d)?;
        n.children
            .values()
            .find(|c| {
                self.tree.get(**c).and_then(|cn| cn.name.as_deref()).is_some_and(|cn| {
                    if case_sensitive { cn == name } else { cn.eq_ignore_ascii_case(name) }
                })
            })
            .map(|c| pack(*c))
    }

    fn child_names(&self, d: DisplayId) -> Vec<String> {
        let Some(n) = self.node(d) else {
            return Vec::new();
        };
        n.children
            .values()
            .rev()
            .filter_map(|c| {
                let cn = self.tree.get(*c)?;
                if matches!(cn.kind, NodeKind::Clip(_) | NodeKind::Button(_) | NodeKind::EditText(_)) {
                    cn.name.clone()
                } else {
                    None
                }
            })
            .collect()
    }

    fn display_kind(&self, d: DisplayId) -> DisplayKind {
        match self.node(d).map(|n| n.kind) {
            Some(NodeKind::Clip(_)) => DisplayKind::Clip,
            Some(NodeKind::Button(_)) => DisplayKind::Button,
            Some(NodeKind::EditText(_)) => DisplayKind::Text,
            _ => DisplayKind::Other,
        }
    }

    fn version_of(&self, _d: DisplayId) -> u8 {
        self.version()
    }

    fn symbol_name(&self, d: DisplayId) -> Option<String> {
        let n = self.node(d)?;
        if let Some(s) = &n.script.symbol {
            return Some(s.to_string());
        }
        match n.kind {
            NodeKind::Clip(st) if st.sprite != 0 && st.sprite != EMPTY_SPRITE => self.library.export_name(st.sprite).map(str::to_string),
            _ => None,
        }
    }

    fn path(&self, d: DisplayId) -> String {
        let mut parts = Vec::new();
        let mut cur = Some(unpack(d));
        while let Some(c) = cur {
            let Some(n) = self.tree.get(c) else {
                break;
            };
            if n.parent.is_none() {
                break;
            }
            parts.push(n.name.clone().unwrap_or_default());
            cur = n.parent;
        }
        let mut s = String::from("_level0");
        for p in parts.iter().rev() {
            s.push('.');
            s.push_str(p);
        }
        s
    }

    fn get_clip_prop(&mut self, d: DisplayId, p: ClipProp) -> Value {
        let id = unpack(d);
        let Some(n) = self.tree.get(id) else {
            return Value::Undefined;
        };
        let m = n.matrix;
        match p {
            ClipProp::X => Value::Number(m.tx as f64 / 20.0),
            ClipProp::Y => Value::Number(m.ty as f64 / 20.0),
            ClipProp::XScale => Value::Number(self.xform(id).sx * 100.0),
            ClipProp::YScale => Value::Number(self.xform(id).sy * 100.0),
            ClipProp::Rotation => Value::Number(norm_deg(self.xform(id).rot.to_degrees())),
            ClipProp::Alpha => Value::Number(n.cxform.mult[3] as f64 * 100.0),
            ClipProp::Visible => Value::Bool(n.visible),
            ClipProp::CurrentFrame => match n.kind {
                NodeKind::Clip(st) => Value::Number(st.frame.max(1) as f64),
                _ => Value::Number(1.0),
            },
            ClipProp::TotalFrames => match n.kind {
                NodeKind::Clip(st) => Value::Number(self.frame_count_of(&st) as f64),
                _ => Value::Number(1.0),
            },
            ClipProp::FramesLoaded => match n.kind {
                NodeKind::Clip(st) if st.sprite == 0 => Value::Number(self.root.timeline.frames_loaded() as f64),
                NodeKind::Clip(st) => Value::Number(self.frame_count_of(&st) as f64),
                _ => Value::Number(1.0),
            },
            ClipProp::Width | ClipProp::Height => {
                let b = self.local_bounds(id).transform(&m);
                let v = if b.is_empty() {
                    0.0
                } else if p == ClipProp::Width {
                    b.width() as f64 / 20.0
                } else {
                    b.height() as f64 / 20.0
                };
                Value::Number((v * 20.0).round() / 20.0)
            }
            ClipProp::Name => Value::from(n.name.clone().unwrap_or_default()),
            ClipProp::Target => {
                let path = self.path(d);
                let t = path.strip_prefix("_level0").unwrap_or(&path).replace('.', "/");
                Value::from(if t.is_empty() { "/".to_string() } else { t })
            }
            ClipProp::DropTarget => Value::str(""),
            ClipProp::Url => Value::from(self.config.url.clone()),
            ClipProp::HighQuality => Value::Number(match self.config.quality {
                crate::Quality::Low => 0.0,
                crate::Quality::Medium => 1.0,
                crate::Quality::High => 1.0,
            }),
            ClipProp::FocusRect => Value::Bool(true),
            ClipProp::SoundBufTime => Value::Number(5.0),
            ClipProp::Quality => Value::str(match self.config.quality {
                crate::Quality::Low => "LOW",
                crate::Quality::Medium => "MEDIUM",
                crate::Quality::High => "HIGH",
            }),
            ClipProp::XMouse | ClipProp::YMouse => {
                let w = self.world_matrix(id);
                let (x, y) = match w.invert() {
                    Some(inv) => inv.apply(self.mouse.0 * 20.0, self.mouse.1 * 20.0),
                    None => (0.0, 0.0),
                };
                let v = if p == ClipProp::XMouse { x } else { y };
                Value::Number((v as f64 / 20.0 * 20.0).round() / 20.0)
            }
        }
    }

    fn set_clip_prop(&mut self, d: DisplayId, p: ClipProp, v: Value) {
        let id = unpack(d);
        if self.tree.get(id).is_none() {
            return;
        }
        match p {
            ClipProp::X | ClipProp::Y => {
                let t = (num(&v) * 20.0) as i32 as f32;
                if let Some(n) = self.tree.get_mut(id) {
                    if p == ClipProp::X {
                        n.matrix.tx = t;
                    } else {
                        n.matrix.ty = t;
                    }
                    n.script.transformed = true;
                }
                self.tree.mark_dirty(id);
            }
            ClipProp::XScale | ClipProp::YScale => {
                let mut x = self.xform(id);
                if p == ClipProp::XScale {
                    x.sx = num(&v) / 100.0;
                } else {
                    x.sy = num(&v) / 100.0;
                }
                self.set_xform(id, x);
            }
            ClipProp::Rotation => {
                let mut x = self.xform(id);
                x.rot = norm_deg(num(&v)).to_radians();
                self.set_xform(id, x);
            }
            ClipProp::Alpha => {
                if let Some(n) = self.tree.get_mut(id) {
                    n.cxform.mult[3] = (num(&v) / 100.0) as f32;
                    n.script.transformed = true;
                }
                self.tree.mark_dirty(id);
            }
            ClipProp::Visible => {
                let b = matches!(v, Value::Bool(true));
                if let Some(n) = self.tree.get_mut(id) {
                    n.visible = b;
                }
                self.tree.mark_dirty(id);
            }
            ClipProp::Width | ClipProp::Height => {
                let b = self.local_bounds(id);
                if b.is_empty() {
                    return;
                }
                let target = num(&v) * 20.0;
                let mut x = self.xform(id);
                // Scale along the axis so the transformed size matches.
                let m = self.tree.get(id).map(|n| n.matrix).unwrap_or_default();
                let cur = b.transform(&m);
                let (cur_w, local) = if p == ClipProp::Width {
                    (cur.width() as f64, b.width() as f64)
                } else {
                    (cur.height() as f64, b.height() as f64)
                };
                if local <= 0.0 {
                    return;
                }
                let rotated = x.rot.rem_euclid(std::f64::consts::PI) > 1e-6;
                if p == ClipProp::Width {
                    if rotated && cur_w > 0.0 {
                        x.sx *= target / cur_w;
                    } else {
                        x.sx = target / local * x.sx.signum().max(if x.sx == 0.0 { 1.0 } else { -1.0 });
                    }
                } else if rotated && cur_w > 0.0 {
                    x.sy *= target / cur_w;
                } else {
                    x.sy = target / local * x.sy.signum().max(if x.sy == 0.0 { 1.0 } else { -1.0 });
                }
                self.set_xform(id, x);
            }
            ClipProp::Name => {
                if let (Some(n), Value::String(s)) = (self.tree.get_mut(id), &v) {
                    n.name = Some(s.to_string());
                }
            }
            ClipProp::Quality | ClipProp::HighQuality => {}
            _ => {}
        }
    }

    fn goto(&mut self, d: DisplayId, f: FrameRef, play: bool) {
        let id = unpack(d);
        if !matches!(self.tree.get(id).map(|n| n.kind), Some(NodeKind::Clip(_))) {
            return;
        }
        match self.frame_number(id, &f) {
            Some(n) => self.ctx().goto(id, n, play),
            None => self.ctx().set_playing(id, play),
        }
    }

    fn set_playing(&mut self, d: DisplayId, playing: bool) {
        self.ctx().set_playing(unpack(d), playing);
    }

    fn step_frame(&mut self, d: DisplayId, delta: i32) {
        let id = unpack(d);
        let Some(NodeKind::Clip(st)) = self.tree.get(id).map(|n| n.kind) else {
            return;
        };
        let f = st.frame as i32 + delta;
        if f >= 1 {
            self.ctx().goto(id, f as u16, false);
        } else {
            self.ctx().set_playing(id, false);
        }
    }

    fn frame_actions(&self, d: DisplayId, f: FrameRef) -> Vec<BlockRef> {
        let id = unpack(d);
        let Some(NodeKind::Clip(st)) = self.tree.get(id).map(|n| n.kind) else {
            return Vec::new();
        };
        let Some(n) = self.frame_number(id, &f) else {
            return Vec::new();
        };
        let list = if st.sprite == 0 {
            self.root.frame_actions.get(n as usize - 1).cloned()
        } else {
            self.sprite_def(&st).and_then(|s| s.frame_actions.get(n as usize - 1).cloned())
        };
        list.unwrap_or_default().into_iter().map(block).collect()
    }

    fn frame_loaded(&self, d: DisplayId, f: FrameRef) -> bool {
        let id = unpack(d);
        let Some(NodeKind::Clip(st)) = self.tree.get(id).map(|n| n.kind) else {
            return true;
        };
        if st.sprite != 0 || self.complete {
            return true;
        }
        match self.frame_number(id, &f) {
            Some(n) => n <= self.root.timeline.frames_loaded(),
            None => false,
        }
    }

    fn bytes_loaded(&self, d: DisplayId) -> (f64, f64) {
        let total = self.header.as_ref().map(|h| h.uncompressed_len as f64).unwrap_or(0.0);
        let root = self.node(d).is_some_and(|n| n.parent.is_none());
        if !root || self.complete {
            return (total, total);
        }
        ((self.bytes_in() as f64).min(total - 1.0).max(0.0), total)
    }

    fn attach_movie(&mut self, d: DisplayId, symbol: &str, name: &str, depth: i32) -> Option<DisplayId> {
        let parent = unpack(d);
        let ch = self.library.exported(symbol).or_else(|| {
            if self.version() <= 6 { self.library.exported_ci(symbol) } else { None }
        })?;
        if !matches!(self.library.get(ch), Some(Character::Sprite(_))) {
            return None;
        }
        self.script_create(parent, ch, name, depth, Some(symbol)).map(pack)
    }

    fn duplicate(&mut self, d: DisplayId, name: &str, depth: i32) -> Option<DisplayId> {
        let src = unpack(d);
        let n = self.tree.get(src)?;
        let parent = n.parent?;
        let NodeKind::Clip(st) = n.kind else {
            return None;
        };
        let (matrix, cxform, visible, filters, blend, clip_actions, symbol, drawing) = (
            n.matrix,
            n.cxform,
            n.visible,
            n.filters.clone(),
            n.blend,
            n.script.clip_actions.clone(),
            n.script.symbol.clone(),
            n.script.drawing.clone(),
        );
        if let Some(old) = self.tree.child_at(parent, depth) {
            self.ctx().remove_node(old);
        }
        let state = PlaceState { matrix, cxform, visible, filters: filters.into(), blend, ..PlaceState::default() };
        let id = if st.sprite == EMPTY_SPRITE {
            let mut node = crate::display::Node::new(NodeKind::Clip(ClipState { sprite: EMPTY_SPRITE, frame: 0, playing: true }), depth);
            apply_state(&mut node, &state, true);
            self.tree.insert(parent, depth, node)
        } else {
            self.ctx().instantiate(parent, depth, st.sprite, &state, 0, false, clip_actions, symbol)?
        };
        if let Some(n) = self.tree.get_mut(id) {
            n.name = Some(name.to_string());
            n.script.drawing = drawing;
            n.script.transformed = true;
        }
        self.ctx().first_frame(id, true);
        Some(pack(id))
    }

    fn create_empty(&mut self, d: DisplayId, name: &str, depth: i32) -> Option<DisplayId> {
        let parent = unpack(d);
        if self.tree.get(parent).is_none() {
            return None;
        }
        if let Some(old) = self.tree.child_at(parent, depth) {
            self.ctx().remove_node(old);
        }
        let mut node = crate::display::Node::new(NodeKind::Clip(ClipState { sprite: EMPTY_SPRITE, frame: 0, playing: true }), depth);
        node.name = Some(name.to_string());
        let id = self.tree.insert(parent, depth, node);
        self.ctx().first_frame(id, false);
        Some(pack(id))
    }

    fn remove_clip(&mut self, d: DisplayId) {
        let id = unpack(d);
        let Some(n) = self.tree.get(id) else {
            return;
        };
        if n.parent.is_none() || n.depth < 0 || n.depth >= 2_130_690_032 {
            return;
        }
        if self.drag.is_some_and(|g| g.node == id) {
            self.drag = None;
        }
        self.ctx().remove_node(id);
    }

    fn swap_depths(&mut self, d: DisplayId, depth: Option<i32>, with: Option<DisplayId>) {
        let id = unpack(d);
        let Some(n) = self.tree.get(id) else {
            return;
        };
        let Some(parent) = n.parent else {
            return;
        };
        let target = match (depth, with) {
            (Some(t), _) => t,
            (None, Some(w)) => {
                let Some(wn) = self.tree.get(unpack(w)) else {
                    return;
                };
                if wn.parent != Some(parent) {
                    return;
                }
                wn.depth
            }
            _ => return,
        };
        if !(-TIMELINE_DEPTH_OFFSET..=2_130_690_044).contains(&target) {
            return;
        }
        let other = self.tree.child_at(parent, target);
        self.tree.move_depth(id, target);
        for x in [Some(id), other].into_iter().flatten() {
            if let Some(n) = self.tree.get_mut(x) {
                n.placed_by_timeline = false;
                n.script.transformed = true;
            }
        }
    }

    fn depth(&self, d: DisplayId) -> i32 {
        self.node(d).map(|n| n.depth).unwrap_or(0)
    }

    fn next_highest_depth(&self, d: DisplayId) -> i32 {
        self.node(d).and_then(|n| n.children.keys().next_back().copied()).map(|m| (m + 1).max(0)).unwrap_or(0)
    }

    fn instance_at_depth(&self, d: DisplayId, depth: i32) -> Option<DisplayId> {
        self.tree.child_at(unpack(d), depth).map(pack)
    }

    fn hit_test_point(&mut self, d: DisplayId, x: f64, y: f64, shape: bool) -> bool {
        let id = unpack(d);
        let Some(n) = self.tree.get(id) else {
            return false;
        };
        let (sx, sy) = ((x * 20.0) as f32, (y * 20.0) as f32);
        if !shape {
            let b = self.local_bounds(id).transform(&self.world_matrix(id));
            return !b.is_empty() && sx >= b.x0 && sx <= b.x1 && sy >= b.y0 && sy <= b.y1;
        }
        let pm = n.parent.map(|p| self.world_matrix(p)).unwrap_or_default();
        let Some(inv) = pm.invert() else {
            return false;
        };
        let (px, py) = inv.apply(sx, sy);
        crate::hit::node_hit(&self.tree, &self.library, id, px, py, true, false)
    }

    fn hit_test_clip(&mut self, d: DisplayId, other: DisplayId) -> bool {
        let (a, b) = (unpack(d), unpack(other));
        if self.tree.get(a).is_none() || self.tree.get(b).is_none() {
            return false;
        }
        let ba = self.local_bounds(a).transform(&self.world_matrix(a));
        let bb = self.local_bounds(b).transform(&self.world_matrix(b));
        !ba.is_empty() && !bb.is_empty() && ba.x0 <= bb.x1 && bb.x0 <= ba.x1 && ba.y0 <= bb.y1 && bb.y0 <= ba.y1
    }

    fn bounds(&mut self, d: DisplayId, space: Option<DisplayId>) -> (f64, f64, f64, f64) {
        let id = unpack(d);
        let local = self.local_bounds(id);
        if local.is_empty() {
            return (EMPTY_BOUND, EMPTY_BOUND, EMPTY_BOUND, EMPTY_BOUND);
        }
        let to_space = match space {
            Some(s) if self.tree.contains(unpack(s)) => self.world_matrix(unpack(s)).invert().unwrap_or_default(),
            Some(_) => Matrix::IDENTITY,
            None => self.world_matrix(id).invert().unwrap_or_default(),
        };
        let b = local.transform(&to_space.mul(&self.world_matrix(id)));
        (b.x0 as f64 / 20.0, b.y0 as f64 / 20.0, b.x1 as f64 / 20.0, b.y1 as f64 / 20.0)
    }

    fn local_to_global(&mut self, d: DisplayId, x: f64, y: f64) -> (f64, f64) {
        let m = self.world_matrix(unpack(d));
        let (gx, gy) = m.apply((x * 20.0) as f32, (y * 20.0) as f32);
        (gx as f64 / 20.0, gy as f64 / 20.0)
    }

    fn global_to_local(&mut self, d: DisplayId, x: f64, y: f64) -> (f64, f64) {
        let m = self.world_matrix(unpack(d)).invert().unwrap_or_default();
        let (lx, ly) = m.apply((x * 20.0) as f32, (y * 20.0) as f32);
        (lx as f64 / 20.0, ly as f64 / 20.0)
    }

    fn start_drag(&mut self, d: DisplayId, lock_center: bool, rect: Option<(f64, f64, f64, f64)>) {
        let id = unpack(d);
        let Some(n) = self.tree.get(id) else {
            return;
        };
        let pm = n.parent.map(|p| self.world_matrix(p)).unwrap_or_default();
        let (mx, my) = pm.invert().unwrap_or_default().apply(self.mouse.0 * 20.0, self.mouse.1 * 20.0);
        let offset = (n.matrix.tx - mx, n.matrix.ty - my);
        let rect = rect.map(|(l, t, r, b)| ((l * 20.0) as f32, (t * 20.0) as f32, (r * 20.0) as f32, (b * 20.0) as f32));
        self.drag = Some(Drag { node: id, lock_center, offset, rect });
        self.update_drag();
    }

    fn stop_drag(&mut self) {
        self.drag = None;
    }

    fn set_mask(&mut self, d: DisplayId, mask: Option<DisplayId>) {
        let id = unpack(d);
        let old = self.tree.get(id).and_then(|n| n.script.masked_by);
        if let Some(o) = old {
            if let Some(n) = self.tree.get_mut(o) {
                n.script.is_mask = false;
            }
        }
        let m = mask.map(unpack).filter(|m| self.tree.contains(*m));
        if let Some(n) = self.tree.get_mut(id) {
            n.script.masked_by = m;
        }
        if let Some(m) = m {
            if let Some(n) = self.tree.get_mut(m) {
                n.script.is_mask = true;
            }
        }
        self.tree.mark_dirty(id);
    }

    fn draw(&mut self, d: DisplayId, cmd: DrawCmd) {
        let id = unpack(d);
        let tw = |v: f64| (v * 20.0) as i32;
        let Some(dr) = self.drawing_mut(id) else {
            return;
        };
        match cmd {
            DrawCmd::Clear => dr.clear(),
            DrawCmd::LineStyle { width, color, alpha, caps, joints, miter, no_scale, .. } => match width {
                Some(w) if !w.is_nan() => {
                    let cap = match caps.as_deref() {
                        Some("none") => 1,
                        Some("square") => 2,
                        _ => 0,
                    };
                    let join = match joints.as_deref() {
                        Some("bevel") => 1,
                        Some("miter") => 2,
                        _ => 0,
                    };
                    let mut flags = 0;
                    match no_scale.as_deref() {
                        Some("none") => flags |= flint_swf::tags::shape::LINE_NO_HSCALE | flint_swf::tags::shape::LINE_NO_VSCALE,
                        Some("horizontal") => flags |= flint_swf::tags::shape::LINE_NO_HSCALE,
                        Some("vertical") => flags |= flint_swf::tags::shape::LINE_NO_VSCALE,
                        _ => {}
                    }
                    dr.line_style(Some(flint_swf::LineStyle {
                        width: (w.clamp(0.0, 255.0) * 20.0) as u16,
                        color: crate::drawing::rgba(color, alpha),
                        start_cap: cap,
                        end_cap: cap,
                        join,
                        miter: if join == 2 { Some(miter.clamp(1.0, 255.0) as f32) } else { None },
                        fill: None,
                        flags,
                    }))
                }
                _ => dr.line_style(None),
            },
            DrawCmd::BeginFill { color, alpha } => dr.begin_fill(crate::drawing::solid(color, alpha)),
            DrawCmd::BeginGradientFill { radial, colors, alphas, ratios, matrix, spread, interpolation, focal } => {
                dr.begin_fill(crate::drawing::gradient(radial, &colors, &alphas, &ratios, matrix, &spread, &interpolation, focal))
            }
            DrawCmd::BeginBitmapFill { .. } => dr.begin_fill(crate::drawing::solid(0, 0.0)),
            DrawCmd::EndFill => dr.end_fill(),
            DrawCmd::MoveTo(x, y) => dr.move_to(tw(x), tw(y)),
            DrawCmd::LineTo(x, y) => dr.line_to(tw(x), tw(y)),
            DrawCmd::CurveTo(cx, cy, x, y) => dr.curve_to(tw(cx), tw(cy), tw(x), tw(y)),
        }
        self.tree.mark_dirty(id);
    }

    fn set_filters(&mut self, d: DisplayId, filters: Vec<flint_swf::Filter>) {
        let id = unpack(d);
        if let Some(n) = self.tree.get_mut(id) {
            n.filters = filters;
            n.script.transformed = true;
        }
        self.tree.mark_dirty(id);
    }

    fn set_color_transform(&mut self, d: DisplayId, ct: [f64; 8]) {
        let id = unpack(d);
        if let Some(n) = self.tree.get_mut(id) {
            for i in 0..4 {
                n.cxform.mult[i] = ct[i] as f32;
                n.cxform.add[i] = ct[i + 4] as f32;
            }
            n.script.transformed = true;
        }
        self.tree.mark_dirty(id);
    }

    fn color_transform(&mut self, d: DisplayId) -> [f64; 8] {
        let Some(n) = self.node(d) else {
            return [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        };
        let c = n.cxform;
        [
            c.mult[0] as f64,
            c.mult[1] as f64,
            c.mult[2] as f64,
            c.mult[3] as f64,
            c.add[0] as f64,
            c.add[1] as f64,
            c.add[2] as f64,
            c.add[3] as f64,
        ]
    }

    fn set_enabled(&mut self, d: DisplayId, enabled: bool) {
        if let Some(n) = self.tree.get_mut(unpack(d)) {
            n.script.disabled = !enabled;
        }
    }

    fn mouse_position(&self) -> (f64, f64) {
        (self.mouse.0 as f64, self.mouse.1 as f64)
    }

    fn key_down(&self, code: u8) -> bool {
        self.keys[code as usize]
    }

    fn last_key(&self) -> (u8, u32) {
        self.last_key
    }

    fn stage_size(&self) -> (f64, f64) {
        match &self.header {
            Some(h) => (Bounds::from_swf(&h.stage).width() as f64 / 20.0, Bounds::from_swf(&h.stage).height() as f64 / 20.0),
            None => (550.0, 400.0),
        }
    }

    fn now_ms(&mut self) -> f64 {
        self.clock_ms.floor()
    }

    fn wall_ms(&self) -> f64 {
        match self.config.wall_clock {
            Some(f) => f(),
            None => self.clock_ms,
        }
    }

    fn date_ms(&mut self) -> f64 {
        self.config.epoch_ms + self.clock_ms
    }

    fn tz_offset_min(&self) -> f64 {
        self.config.tz_offset_min
    }

    fn random(&mut self) -> f64 {
        if !self.config.bench {
            if let Some(f) = self.config.random {
                return f();
            }
        }
        self.xorshift()
    }

    fn navigate(&mut self, url: &str, target: &str) {
        let lower = url.trim().to_ascii_lowercase();
        if lower.starts_with("http:") || lower.starts_with("https:") {
            self.requests.push(Request::Navigate { url: url.trim().to_string(), target: target.to_string() });
        }
    }

    fn fscommand(&mut self, cmd: &str, args: &str) {
        self.requests.push(Request::FsCommand { command: cmd.to_string(), args: args.to_string() });
    }

    fn trace(&mut self, msg: &str) {
        self.requests.push(Request::Trace(msg.to_string()));
    }

    fn movie_url(&self, _swf: u32) -> String {
        self.config.url.clone()
    }

    fn quality(&self) -> String {
        match self.config.quality {
            crate::Quality::Low => "LOW",
            crate::Quality::Medium => "MEDIUM",
            crate::Quality::High => "HIGH",
        }
        .into()
    }

    fn action_bytes(&self, b: BlockRef) -> Option<Vec<u8>> {
        let end = b.start as usize + b.len as usize;
        self.library.action_data.get(b.start as usize..end).map(|s| s.to_vec())
    }
}

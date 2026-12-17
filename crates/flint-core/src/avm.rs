//! The player as AVM1's host: display objects by id, their properties,
//! timelines, the drawing API, hit tests, time and the page.

use std::collections::HashMap;

use flint_avm1::{
    Avm1, Avm1Host, BlockRef, Broadcaster, ClipProp, DisplayId, DisplayKind, DrawCmd, FrameRef, HostEvent, LoadKind, LoadTarget, SoundStart, SwfId,
    TextFormatData, TextProp, Value,
};

use crate::library::CharacterId;
use crate::display::{ClipState, NodeId, NodeKind, Xform};
use crate::events::{Drag, Listeners, ScriptEvent};
use crate::frame::{TIMELINE_DEPTH_OFFSET, apply_state};
use crate::geom::{Bounds, Matrix};
use crate::library::{ActionRef, Character};
use crate::timeline::PlaceState;
use crate::{Player, Request};

/// The sprite id of clips made by createEmptyMovieClip (no timeline).
pub const EMPTY_SPRITE: CharacterId = 0xFFFF;

/// Flash's bounds for an empty clip.
const EMPTY_BOUND: f64 = 6710886.35;

pub fn pack(id: NodeId) -> DisplayId {
    ((id.index as u64) << 32) | id.generation as u64
}

pub fn unpack(d: DisplayId) -> NodeId {
    NodeId { index: (d >> 32) as u32, generation: d as u32 }
}

fn sound_id((movie, id): (SwfId, u16)) -> CharacterId {
    (movie << 16) | id as CharacterId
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
pub(crate) fn norm_deg(d: f64) -> f64 {
    let mut d = d % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    d
}

pub(crate) fn decompose(m: &Matrix) -> Xform {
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

/// Fetches the page is doing for scripts.
#[derive(Default)]
pub struct Loads {
    pub next: u32,
    pub pending: HashMap<u32, LoadKind>,
    /// Finished fetches, handled at the start of the next tick.
    pub done: Vec<(u32, Result<Vec<u8>, String>)>,
    /// Bytes loaded and total of movie loads, by target.
    pub progress: HashMap<(bool, u64), (f64, f64)>,
}

fn target_key(t: &LoadTarget) -> (bool, u64) {
    match *t {
        LoadTarget::Clip(d) => (false, d),
        LoadTarget::Level(n) => (true, n as i64 as u64),
    }
}

/// What a loaded movie file is.
fn movie_kind(b: &[u8]) -> Option<&'static str> {
    match b {
        [b'F' | b'C' | b'Z', b'W', b'S', ..] => Some("swf"),
        [0xFF, 0xD8, ..] => Some("jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [b'G', b'I', b'F', ..] => Some("gif"),
        _ => None,
    }
}

impl Player {
    /// `_url` and SharedObject keys: the configured movie URL, else the
    /// URL the movie came from.
    pub(crate) fn shown_url(&self) -> String {
        if self.config.movie_url.is_empty() { self.config.url.clone() } else { self.config.movie_url.clone() }
    }

    /// Takes a clip's loaded content away (loadMovie, unloadMovie): its
    /// children go and it becomes an empty clip.
    fn empty_clip(&mut self, id: NodeId) {
        let Some(n) = self.tree.get(id) else {
            return;
        };
        if !matches!(n.kind, NodeKind::Clip(_)) || n.parent.is_none() {
            return;
        }
        let kids: Vec<NodeId> = self.tree.children(id).collect();
        for k in kids {
            self.ctx().remove_node(k);
        }
        if let Some(n) = self.tree.get_mut(id) {
            n.kind = NodeKind::Clip(ClipState { sprite: EMPTY_SPRITE, frame: 1, playing: false });
        }
        self.tree.mark_dirty(id);
    }

    /// Hands finished fetches to the scripts that asked for them.
    ///
    /// Loaded movies are not run: a clip that loads one is emptied and
    /// the MovieClipLoader events fire (see the ledger's ruling on child
    /// SWFs). Every movie load in the corpus fetches an ad or a tracking
    /// pixel from a server that is gone.
    fn finish_loads(&mut self, avm: &mut Avm1) {
        if self.loads.done.is_empty() {
            return;
        }
        for (id, result) in std::mem::take(&mut self.loads.done) {
            let Some(kind) = self.loads.pending.remove(&id) else {
                continue;
            };
            match kind {
                LoadKind::Data(o) => {
                    let text = result.ok().map(|b| String::from_utf8_lossy(&b).into_owned());
                    avm.data_loaded(self, o, text);
                }
                LoadKind::Variables(d) => {
                    if let Ok(b) = result {
                        avm.variables_loaded(self, d, &String::from_utf8_lossy(&b));
                    }
                }
                LoadKind::Movie { target, loader } => {
                    let key = target_key(&target);
                    match result.as_ref().ok().and_then(|b| movie_kind(b).map(|_| b.len() as f64)) {
                        Some(len) => {
                            self.loads.progress.insert(key, (len, len));
                            if let LoadTarget::Clip(d) = target {
                                self.empty_clip(unpack(d));
                            }
                            avm.movie_loaded(self, target, loader, Some(len));
                        }
                        None => {
                            self.loads.progress.remove(&key);
                            avm.movie_loaded(self, target, loader, None);
                        }
                    }
                }
            }
        }
        avm.run_queue(self);
        self.report(avm);
    }

    /// Runs every queued script event to completion.
    pub(crate) fn run_scripts(&mut self) {
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return crate::avm2::field_events(self);
        }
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
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return crate::avm2::run_timers(self);
        }
        let Some(mut avm) = self.avm.take() else {
            return;
        };
        self.finish_loads(&mut avm);
        avm.run_timers(self);
        avm.run_sound_complete(self);
        avm.run_queue(self);
        self.report(&mut avm);
        self.avm = Some(avm);
    }

    pub(crate) fn report_errors(&mut self, avm: &mut Avm1) {
        self.report(avm);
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
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return;
        }
        if let Some(avm) = self.avm.as_mut() {
            let tree = &self.tree;
            avm.maybe_collect(|d| tree.contains(unpack(d)));
        }
    }

    fn node(&self, d: DisplayId) -> Option<&crate::display::Node> {
        self.tree.get(unpack(d))
    }

    pub(crate) fn xform(&mut self, id: NodeId) -> Xform {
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

    pub(crate) fn set_xform(&mut self, id: NodeId, x: Xform) {
        if let Some(n) = self.tree.get_mut(id) {
            n.matrix = compose(&x, n.matrix.tx, n.matrix.ty);
            n.script.xform = Some(x);
            n.script.transformed = true;
        }
        self.tree.mark_dirty(id);
    }

    /// The node's bounds in its own coordinates (twips).
    pub(crate) fn local_bounds(&self, id: NodeId) -> Bounds {
        crate::bounds::subtree_bounds(&self.tree, &self.library, id, &Matrix::IDENTITY)
    }

    pub(crate) fn frame_count_of(&self, st: &ClipState) -> u16 {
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

    pub(crate) fn drawing_mut(&mut self, id: NodeId) -> Option<&mut crate::drawing::Drawing> {
        let n = self.tree.get_mut(id)?;
        if !matches!(n.kind, NodeKind::Clip(_)) {
            return None;
        }
        Some(n.script.drawing.get_or_insert_with(Default::default))
    }

    /// Instantiates a library character under `parent` for a script
    /// (attachMovie and friends), replacing what is at `depth`.
    fn script_create(&mut self, parent: NodeId, ch: CharacterId, name: &str, depth: i32, symbol: Option<&str>) -> Option<NodeId> {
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

/// Premultiplied RGBA bytes of an 0xAARRGGBB colour.
pub(crate) fn argb_premultiplied(c: u32) -> [u8; 4] {
    let a = c >> 24;
    let p = |v: u32| (((v & 0xff) * a + 127) / 255) as u8;
    [p(c >> 16), p(c >> 8), p(c), a as u8]
}

pub(crate) fn argb_straight(p: &[u8]) -> u32 {
    let a = p[3] as u32;
    if a == 0 {
        return 0;
    }
    let s = |v: u8| ((v as u32 * 255 + a / 2) / a).min(255);
    (a << 24) | (s(p[0]) << 16) | (s(p[1]) << 8) | s(p[2])
}

impl Player {
    /// Files a BitmapData's pixels as a bitmap character under a free id,
    /// counting down from below the device fonts'.
    fn add_script_bitmap(&mut self, image: crate::Rgba8Image, transparent: bool) -> Option<u32> {
        let id = (1..0xffe0u32).rev().map(|id| self.library.base | id).find(|id| self.library.get(*id).is_none())?;
        self.library.insert(id, Character::Bitmap(std::rc::Rc::new(crate::bitmap::BitmapSource::ready(id, image))));
        self.script_bitmaps.insert(id, transparent);
        Some(id as u32)
    }

    pub(crate) fn drop_bitmap_handle(&mut self, id: CharacterId) {
        if let (Some(h), Some(b)) = (self.bitmap_handles.remove(&id), self.backend.as_mut()) {
            b.release_bitmap(h);
        }
        self.image_epoch = self.image_epoch.wrapping_add(1);
        self.needs_draw = true;
    }

    /// Changes a script's bitmap; the renderer takes it in again when next
    /// drawn. The library's own bitmaps are not changed.
    fn edit_bitmap(&mut self, id: u32, f: impl FnOnce(&mut crate::Rgba8Image)) {
        let id = id as CharacterId;
        if self.script_bitmaps.contains_key(&id) && self.library.bitmap(id).is_some_and(|b| b.edit(f)) {
            self.drop_bitmap_handle(id);
        }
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
                        Listeners::Selection => Broadcaster::Selection,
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

    fn removed(&self, d: DisplayId) -> bool {
        self.tree.get(unpack(d)).is_none_or(|n| n.script.removed)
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
                if n.text.is_some() {
                    self.field_layout(id);
                }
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
            ClipProp::Url => Value::from(self.shown_url()),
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
                // A text field's size is its box, not a scale.
                let target = num(&v) * 20.0;
                if let Some(t) = self.field_mut(id) {
                    if target.is_finite() && target >= 0.0 {
                        if p == ClipProp::Width {
                            t.bounds.x1 = t.bounds.x0 + target as f32;
                        } else {
                            t.bounds.y1 = t.bounds.y0 + target as f32;
                        }
                        t.changed();
                    }
                    self.tree.mark_dirty(id);
                    return;
                }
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

    fn create_text_field(&mut self, d: DisplayId, name: &str, depth: i32, rect: (f64, f64, f64, f64)) -> Option<DisplayId> {
        let parent = unpack(d);
        if !matches!(self.tree.get(parent)?.kind, NodeKind::Clip(_)) {
            return None;
        }
        if let Some(old) = self.tree.child_at(parent, depth) {
            self.ctx().remove_node(old);
        }
        let mut node = crate::display::Node::new(NodeKind::EditText(EMPTY_SPRITE), depth);
        node.name = Some(name.to_string());
        node.matrix.tx = (rect.0 * 20.0) as i32 as f32;
        node.matrix.ty = (rect.1 * 20.0) as i32 as f32;
        node.text = Some(Box::new(crate::text::TextField::new(rect.2.max(0.0) as f32, rect.3.max(0.0) as f32)));
        node.script.swf = self.tree.get(parent).map(|p| p.script.swf).unwrap_or(0);
        let id = self.tree.insert(parent, depth, node);
        Some(pack(id))
    }

    fn text_get(&mut self, d: DisplayId, p: TextProp) -> Value {
        let id = unpack(d);
        let layout = match p {
            TextProp::TextWidth | TextProp::TextHeight | TextProp::MaxScroll | TextProp::BottomScroll | TextProp::MaxHScroll | TextProp::Scroll => {
                self.field_layout(id)
            }
            _ => None,
        };
        let Some(t) = self.field(id) else {
            return Value::Undefined;
        };
        let b = |v: bool| Value::Bool(v);
        let n = |v: f64| Value::Number(v);
        match p {
            TextProp::Text => Value::from(t.text()),
            TextProp::HtmlText => Value::from(t.html_text()),
            TextProp::Html => b(t.html),
            TextProp::TextColor => n(t.format_at(0).color as f64),
            TextProp::TextWidth => n(layout.map(|l| (l.text_width / 20.0).round() as f64).unwrap_or(0.0)),
            TextProp::TextHeight => n(layout.map(|l| (l.text_height / 20.0).round() as f64).unwrap_or(0.0)),
            TextProp::Length => n(t.len() as f64),
            TextProp::Scroll => n(t.scroll as f64),
            TextProp::MaxScroll => n(layout.map(|l| t.max_scroll_of(&l)).unwrap_or(1) as f64),
            TextProp::BottomScroll => n(layout.map(|l| t.bottom_scroll_of(&l)).unwrap_or(1) as f64),
            TextProp::HScroll => n(t.hscroll as f64),
            TextProp::MaxHScroll => n(layout
                .map(|l| ((l.text_width - (t.bounds.x1 - t.bounds.x0 - 2.0 * crate::text::GUTTER)) / 20.0).max(0.0).round() as f64)
                .unwrap_or(0.0)),
            TextProp::Multiline => b(t.multiline),
            TextProp::WordWrap => b(t.word_wrap),
            TextProp::Selectable => b(t.selectable),
            TextProp::Border => b(t.border),
            TextProp::BorderColor => n(t.border_color as f64),
            TextProp::Background => b(t.background),
            TextProp::BackgroundColor => n(t.background_color as f64),
            TextProp::Password => b(t.password),
            TextProp::Type => Value::str(if t.input { "input" } else { "dynamic" }),
            TextProp::MaxChars => {
                if t.max_chars == 0 {
                    Value::Null
                } else {
                    n(t.max_chars as f64)
                }
            }
            TextProp::Restrict => t.restrict.clone().map(Value::from).unwrap_or(Value::Null),
            TextProp::Variable => t.variable.clone().map(Value::from).unwrap_or(Value::Null),
            TextProp::AutoSize => Value::str(t.auto_size.name()),
            TextProp::EmbedFonts => b(t.embed_fonts),
            TextProp::CondenseWhite => b(t.condense_white),
        }
    }

    fn text_set(&mut self, d: DisplayId, p: TextProp, v: Value) {
        let id = unpack(d);
        let s = match &v {
            Value::String(s) => Some(s.to_string()),
            _ => None,
        };
        let x = num(&v);
        let flag = matches!(v, Value::Bool(true));
        let Some(t) = self.field_mut(id) else {
            return;
        };
        match p {
            TextProp::Text => {
                let s = s.unwrap_or_default();
                t.set_text(&s);
                if t.variable.is_some() {
                    t.var_text = None;
                }
            }
            TextProp::HtmlText => {
                let s = s.unwrap_or_default();
                if t.html {
                    t.set_html(&s);
                } else {
                    t.set_text(&s);
                }
            }
            TextProp::Html => {
                t.html = flag;
                t.changed();
            }
            TextProp::TextColor => {
                if x.is_finite() {
                    let c = flint_avm1::value::to_u32(x) & 0xFF_FFFF;
                    let n = t.len();
                    t.apply_format(0, n, &|f| f.color = c);
                    t.new_format.color = c;
                }
            }
            TextProp::Scroll => {
                if x.is_finite() {
                    t.scroll = x.max(1.0) as u32;
                    t.changed();
                }
            }
            TextProp::HScroll => {
                if x.is_finite() {
                    t.hscroll = x.max(0.0) as f32;
                    t.changed();
                }
            }
            TextProp::Multiline => {
                t.multiline = flag;
                t.changed();
            }
            TextProp::WordWrap => {
                t.word_wrap = flag;
                t.changed();
            }
            TextProp::Selectable => t.selectable = flag,
            TextProp::Border => {
                t.border = flag;
                t.changed();
            }
            TextProp::BorderColor => {
                t.border_color = flint_avm1::value::to_u32(x) & 0xFF_FFFF;
                t.changed();
            }
            TextProp::Background => {
                t.background = flag;
                t.changed();
            }
            TextProp::BackgroundColor => {
                t.background_color = flint_avm1::value::to_u32(x) & 0xFF_FFFF;
                t.changed();
            }
            TextProp::Password => {
                t.password = flag;
                t.changed();
            }
            TextProp::Type => match s.as_deref().map(str::to_ascii_lowercase).as_deref() {
                Some("input") => t.input = true,
                Some("dynamic") => t.input = false,
                _ => {}
            },
            TextProp::MaxChars => t.max_chars = if x.is_finite() && x > 0.0 { x as u32 } else { 0 },
            TextProp::Restrict => t.restrict = s,
            TextProp::Variable => {
                t.variable = s;
                t.var_text = None;
            }
            TextProp::AutoSize => {
                t.auto_size = crate::text::AutoSize::parse(s.as_deref().unwrap_or("none"));
                t.changed();
            }
            TextProp::EmbedFonts => {
                t.embed_fonts = flag;
                t.changed();
            }
            TextProp::CondenseWhite => t.condense_white = flag,
            _ => {}
        }
        self.tree.mark_dirty(id);
    }

    fn text_format(&mut self, d: DisplayId, range: Option<(i32, i32)>, new_format: bool) -> TextFormatData {
        let Some(t) = self.field(unpack(d)) else {
            return TextFormatData::default();
        };
        if new_format {
            return format_data(&[&t.new_format]);
        }
        let (b, e) = clamp_range(range, t.len());
        format_data(&t.formats_in(b, e))
    }

    fn set_text_format(&mut self, d: DisplayId, range: Option<(i32, i32)>, f: &TextFormatData, new_format: bool) {
        let id = unpack(d);
        let Some(t) = self.field_mut(id) else {
            return;
        };
        let change = |x: &mut crate::text::Format| apply_format_data(x, f);
        if new_format {
            change(&mut t.new_format);
        } else {
            let (b, e) = clamp_range(range, t.len());
            t.apply_format(b, e, &change);
        }
        self.tree.mark_dirty(id);
    }

    fn replace_sel(&mut self, d: DisplayId, text: &str) {
        let id = unpack(d);
        if let Some(t) = self.field_mut(id) {
            let (b, e) = t.selection();
            t.replace(b, e, text);
        }
    }

    fn focus(&self) -> Option<DisplayId> {
        self.focused_field().map(pack)
    }

    fn set_focus(&mut self, d: Option<DisplayId>) -> bool {
        let id = d.map(unpack).filter(|id| self.field(*id).is_some());
        if d.is_some() && id.is_none() {
            return false;
        }
        self.set_field_focus(id);
        if let Some(t) = id.and_then(|id| self.field_mut(id)) {
            t.select_all();
        }
        true
    }

    fn selection(&self) -> (i32, i32, i32) {
        match self.focused_field().and_then(|f| self.field(f)) {
            Some(t) => {
                let (b, e) = t.selection();
                (b as i32, e as i32, t.sel.1 as i32)
            }
            None => (-1, -1, -1),
        }
    }

    fn set_selection(&mut self, begin: i32, end: i32) {
        if let Some(t) = self.focused_field().and_then(|f| self.field_mut(f)) {
            let n = t.len() as i32;
            let b = begin.clamp(0, n) as usize;
            let e = end.clamp(0, n) as usize;
            t.sel = (b, e);
        }
    }

    fn text_extent(&mut self, f: &TextFormatData, text: &str) -> (f64, f64) {
        let mut t = crate::text::TextField::new(100000.0, 100000.0);
        apply_format_data(&mut t.new_format, f);
        t.set_text(text);
        let fonts = crate::text::Fonts { lib: &self.library, device: &self.device_fonts, missing: std::cell::Cell::new(0) };
        let l = t.layout(&fonts, self.font_gen);
        ((l.text_width / 20.0) as f64, (l.text_height / 20.0) as f64)
    }

    fn remove_clip(&mut self, d: DisplayId) {
        let id = unpack(d);
        let Some(n) = self.tree.get(id) else {
            return;
        };
        if n.script.removed || n.parent.is_none() || n.depth < 0 || n.depth >= 2_130_690_032 {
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
        let Some(parent) = n.parent.filter(|_| !n.script.removed) else {
            return;
        };
        let target = match (depth, with) {
            (Some(t), _) => t,
            (None, Some(w)) => {
                let Some(wn) = self.tree.get(unpack(w)) else {
                    return;
                };
                if wn.script.removed || wn.parent != Some(parent) {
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
        // The point is in _root's coordinates, not the stage's as documented:
        // games that scroll by moving _root pass its children's _x and _y.
        let mut top = id;
        while let Some(p) = self.tree.get(top).and_then(|n| n.parent) {
            top = p;
        }
        let (sx, sy) = self.world_matrix(top).apply((x * 20.0) as f32, (y * 20.0) as f32);
        let Some(n) = self.tree.get(id) else {
            return false;
        };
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

    fn matrix(&mut self, d: DisplayId, world: bool) -> [f64; 6] {
        let id = unpack(d);
        let m = if world { self.world_matrix(id) } else { self.tree.get(id).map(|n| n.matrix).unwrap_or_default() };
        [m.a as f64, m.b as f64, m.c as f64, m.d as f64, m.tx as f64 / 20.0, m.ty as f64 / 20.0]
    }

    fn set_matrix(&mut self, d: DisplayId, m: [f64; 6]) {
        let id = unpack(d);
        if let Some(n) = self.tree.get_mut(id) {
            n.matrix = Matrix {
                a: m[0] as f32,
                b: m[1] as f32,
                c: m[2] as f32,
                d: m[3] as f32,
                tx: (m[4] * 20.0) as f32,
                ty: (m[5] * 20.0) as f32,
            };
            n.script.xform = None;
            n.script.transformed = true;
        }
        self.tree.mark_dirty(id);
    }

    fn blend_mode(&self, d: DisplayId) -> flint_swf::BlendMode {
        self.node(d).map(|n| n.blend).unwrap_or_default()
    }

    fn set_blend_mode(&mut self, d: DisplayId, mode: flint_swf::BlendMode) {
        let id = unpack(d);
        if let Some(n) = self.tree.get_mut(id) {
            n.blend = mode;
        }
        self.tree.mark_dirty(id);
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

    fn attach_bitmap(&mut self, d: DisplayId, bitmap: u32, depth: i32, smooth: bool) {
        let parent = unpack(d);
        let id = bitmap as CharacterId;
        if self.tree.get(parent).is_none() || self.library.bitmap(id).is_none() {
            return;
        }
        if let Some(old) = self.tree.child_at(parent, depth) {
            self.ctx().remove_node(old);
        }
        if smooth {
            self.smooth_bitmaps.insert(id);
        }
        self.ctx().instantiate(parent, depth, id, &PlaceState::default(), 0, false, None, None);
    }

    fn library_bitmap(&mut self, _: flint_avm1::SwfId, name: &str) -> Option<u32> {
        let src = self.library.exported(name).or_else(|| if self.version() <= 6 { self.library.exported_ci(name) } else { None })?;
        let b = self.library.bitmap(src)?.clone();
        if !b.request(self.config.image_decoder.as_mut()) && !self.pending_images.contains(&src) {
            self.pending_images.push(src);
        }
        match b.image() {
            Some(img) => self.add_script_bitmap((*img).clone(), true),
            // A JPEG still decoding in the browser: hand out the library's
            // own bitmap, which draws once it is in.
            None => Some(src as u32),
        }
    }

    fn bitmap_new(&mut self, w: u32, h: u32, transparent: bool, fill: u32) -> Option<u32> {
        let c = argb_premultiplied(if transparent { fill } else { fill | 0xff00_0000 });
        let premultiplied = c.iter().copied().cycle().take((w * h * 4) as usize).collect();
        self.add_script_bitmap(crate::Rgba8Image { width: w, height: h, premultiplied }, transparent)
    }

    fn bitmap_size(&self, id: u32) -> (u32, u32) {
        self.library.bitmap(id as CharacterId).map_or((0, 0), |b| (b.width.get(), b.height.get()))
    }

    fn bitmap_transparent(&self, id: u32) -> bool {
        self.script_bitmaps.get(&(id as CharacterId)).copied().unwrap_or(true)
    }

    fn bitmap_get(&self, id: u32, x: i32, y: i32) -> u32 {
        let Some(img) = self.library.bitmap(id as CharacterId).and_then(|b| b.image()) else {
            return 0;
        };
        if x < 0 || y < 0 || x as u32 >= img.width || y as u32 >= img.height {
            return 0;
        }
        let o = (y as usize * img.width as usize + x as usize) * 4;
        argb_straight(&img.premultiplied[o..o + 4])
    }

    fn bitmap_set(&mut self, id: u32, x: i32, y: i32, argb: u32, keep_alpha: bool) {
        let old = if keep_alpha { self.bitmap_get(id, x, y) } else { argb };
        let opaque = !self.bitmap_transparent(id);
        let c = (argb & 0xff_ffff) | if opaque { 0xff00_0000 } else { old & 0xff00_0000 };
        self.edit_bitmap(id, |img| {
            if x >= 0 && y >= 0 && (x as u32) < img.width && (y as u32) < img.height {
                let o = (y as usize * img.width as usize + x as usize) * 4;
                img.premultiplied[o..o + 4].copy_from_slice(&argb_premultiplied(c));
            }
        });
    }

    fn bitmap_fill_rect(&mut self, id: u32, (x, y, w, h): (i32, i32, i32, i32), argb: u32) {
        let c = argb_premultiplied(if self.bitmap_transparent(id) { argb } else { argb | 0xff00_0000 });
        self.edit_bitmap(id, |img| {
            let (iw, ih) = (img.width as i32, img.height as i32);
            let (x0, x1) = (x.clamp(0, iw), x.saturating_add(w).clamp(0, iw));
            for yy in y.clamp(0, ih)..y.saturating_add(h).clamp(0, ih) {
                for xx in x0..x1 {
                    let o = (yy as usize * iw as usize + xx as usize) * 4;
                    img.premultiplied[o..o + 4].copy_from_slice(&c);
                }
            }
        });
    }

    /// Draws with the page's renderer and reads the pixels back, so the
    /// result is what the stage would show; without a renderer (native
    /// tools) nothing is drawn.
    fn bitmap_draw(&mut self, id: u32, source: flint_avm1::BitmapDrawable, how: flint_avm1::DrawHow) {
        let (w, h) = self.bitmap_size(id);
        if w == 0 || h == 0 {
            return;
        }
        let m = how.matrix.unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).map(|v| v as f32);
        let cx = how.color.map_or(crate::ColorTransform::IDENTITY, |c| {
            let c = c.map(|v| v as f32);
            crate::ColorTransform { mult: [c[0], c[1], c[2], c[3]], add: [c[4], c[5], c[6], c[7]] }
        });
        let opaque = !self.bitmap_transparent(id);
        let source = match source {
            flint_avm1::BitmapDrawable::Display(d) => crate::DrawSource::Node(unpack(d)),
            flint_avm1::BitmapDrawable::Bitmap(b) => crate::DrawSource::Bitmap(b as CharacterId),
        };
        let Some(img) = self.draw_image(w, h, source, m, cx) else {
            return;
        };
        self.edit_bitmap(id, |dst| {
            let pixels = dst.premultiplied.chunks_exact_mut(4).zip(img.premultiplied.chunks_exact(4));
            for (i, (d, s)) in pixels.enumerate() {
                if let Some([cx, cy, cw, ch]) = how.clip {
                    let (x, y) = ((i as u32 % w) as f64 + 0.5, (i as u32 / w) as f64 + 0.5);
                    if x < cx || y < cy || x >= cx + cw || y >= cy + ch {
                        continue;
                    }
                }
                crate::bitmap::composite(how.blend, d, s);
                if opaque {
                    d[3] = 255;
                }
            }
        });
    }

    fn bitmap_color_bounds(&self, id: u32, mask: u32, color: u32, find: bool) -> (u32, u32, u32, u32) {
        let Some(img) = self.library.bitmap(id as CharacterId).and_then(|b| b.image()) else {
            return (0, 0, 0, 0);
        };
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (i, p) in img.premultiplied.chunks_exact(4).enumerate() {
            if ((argb_straight(p) & mask) == color) == find {
                let (x, y) = (i as u32 % img.width, i as u32 / img.width);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
        if x0 == u32::MAX { (0, 0, 0, 0) } else { (x0, y0, x1 - x0, y1 - y0) }
    }

    fn bitmap_dispose(&mut self, id: u32) {
        let id = id as CharacterId;
        if self.script_bitmaps.remove(&id).is_some() {
            self.drop_bitmap_handle(id);
            self.smooth_bitmaps.remove(&id);
            self.library.remove(id);
        }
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

    fn sound_lookup(&self, d: Option<DisplayId>, name: &str) -> Option<(SwfId, u16)> {
        let _ = d;
        let id = if self.version() <= 6 { self.library.exported_ci(name) } else { self.library.exported(name) }?;
        match self.library.get(id) {
            Some(Character::Sound(_)) => Some((id >> 16, id as u16)),
            _ => None,
        }
    }

    fn sound_start(&mut self, s: SoundStart) -> Option<u32> {
        let owner = s.owner.map(unpack);
        let loops = if s.loops == 0 { 1 } else { s.loops };
        self.script_start_sound(sound_id(s.sound), owner, s.offset_s, loops)
    }

    fn sound_stop(&mut self, instance: Option<u32>, sound: Option<(SwfId, u16)>, owner: Option<DisplayId>) {
        self.script_stop_sound(instance, sound.map(sound_id), owner.map(unpack));
    }

    fn stop_all_sounds(&mut self) {
        Player::stop_all_sounds(self);
    }

    fn sound_position(&self, instance: u32) -> Option<f64> {
        self.sound_position_ms(instance)
    }

    fn sound_duration(&self, sound: (SwfId, u16)) -> f64 {
        self.sound_duration_ms(sound_id(sound))
    }

    fn set_sound_transform(&mut self, owner: Option<DisplayId>, volume: f64, pan: f64) {
        Player::set_sound_transform(self, owner.map(unpack), volume, pan);
    }

    fn sound_transform(&self, owner: Option<DisplayId>) -> (f64, f64) {
        Player::sound_transform(self, owner.map(unpack))
    }

    fn finished_sounds(&mut self) -> Vec<u32> {
        self.take_finished_sounds()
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
        self.script_clock().floor()
    }

    fn wall_ms(&self) -> f64 {
        match self.config.wall_clock {
            Some(f) => f(),
            None => self.clock_ms,
        }
    }

    fn date_ms(&mut self) -> f64 {
        self.config.epoch_ms + self.script_clock()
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
        self.rng.next_f64()
    }

    fn random_int(&mut self, max: i32) -> i32 {
        if self.config.bench || self.config.random.is_none() {
            return self.rng.below(max);
        }
        if max > 0 { (self.random() * max as f64) as i32 } else { 0 }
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
        self.shown_url()
    }

    fn load_url(&mut self, url: &str, method: &str, data: Option<String>, kind: LoadKind) {
        let id = self.loads.next;
        self.loads.next = self.loads.next.wrapping_add(1).max(1);
        let post = method.eq_ignore_ascii_case("POST");
        let mut url = url.to_string();
        let mut body = None;
        if let Some(d) = data {
            if post {
                body = Some(d);
            } else if !d.is_empty() {
                url.push(if url.contains('?') { '&' } else { '?' });
                url.push_str(&d);
            }
        }
        if let LoadKind::Movie { target, .. } = &kind {
            self.loads.progress.insert(target_key(target), (0.0, 0.0));
        }
        self.loads.pending.insert(id, kind);
        self.requests.push(Request::Load { id, url, method: if post { "POST".into() } else { "GET".into() }, body });
    }

    fn unload_movie(&mut self, target: LoadTarget) {
        if let LoadTarget::Clip(d) = target {
            self.empty_clip(unpack(d));
        }
    }

    fn load_progress(&self, target: LoadTarget) -> Option<(f64, f64)> {
        self.loads.progress.get(&target_key(&target)).copied()
    }

    fn storage_get(&self, key: &str) -> Option<String> {
        self.config.storage.get(key)
    }

    fn storage_set(&mut self, key: &str, value: &str) -> bool {
        self.config.storage.set(key, value)
    }

    fn storage_remove(&mut self, key: &str) {
        self.config.storage.remove(key)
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
        self.library.movie_bytes(b.start)?.get(..b.len as usize).map(|s| s.to_vec())
    }

    fn movie_bytes(&self, _: SwfId, at: u32) -> Option<Vec<u8>> {
        self.library.movie_bytes(at).map(|s| s.to_vec())
    }
}

fn clamp_range(range: Option<(i32, i32)>, len: usize) -> (usize, usize) {
    match range {
        None => (0, len),
        Some((b, e)) => {
            let b = b.clamp(0, len as i32) as usize;
            let e = e.clamp(0, len as i32) as usize;
            (b.min(e), e.max(b))
        }
    }
}

/// A TextFormat from formats: fields that differ between them are None.
pub(crate) fn format_data(fs: &[&crate::text::Format]) -> TextFormatData {
    fn same<T: PartialEq + Clone>(fs: &[&crate::text::Format], get: impl Fn(&crate::text::Format) -> T) -> Option<T> {
        let first = get(fs.first()?);
        fs.iter().all(|f| get(f) == first).then_some(first)
    }
    TextFormatData {
        font: same(fs, |f| f.font.to_string()),
        size: same(fs, |f| f.size as f64),
        color: same(fs, |f| f.color),
        bold: same(fs, |f| f.bold),
        italic: same(fs, |f| f.italic),
        underline: same(fs, |f| f.underline),
        url: same(fs, |f| f.url.to_string()),
        target: same(fs, |f| f.target.to_string()),
        align: same(fs, |f| f.align.name().to_string()),
        left_margin: same(fs, |f| f.left_margin as f64),
        right_margin: same(fs, |f| f.right_margin as f64),
        indent: same(fs, |f| f.indent as f64),
        leading: same(fs, |f| f.leading as f64),
        block_indent: same(fs, |f| f.block_indent as f64),
        bullet: same(fs, |f| f.bullet),
        letter_spacing: same(fs, |f| f.letter_spacing as f64),
        kerning: same(fs, |f| f.kerning),
        tab_stops: same(fs, |f| f.tab_stops.iter().map(|x| *x as f64).collect::<Vec<_>>()),
    }
}

pub(crate) fn apply_format_data(x: &mut crate::text::Format, f: &TextFormatData) {
    if let Some(v) = &f.font {
        x.font = std::rc::Rc::from(v.as_str());
    }
    if let Some(v) = f.size {
        if v.is_finite() && v > 0.0 {
            x.size = v as f32;
        }
    }
    if let Some(v) = f.color {
        x.color = v & 0xFF_FFFF;
    }
    if let Some(v) = f.bold {
        x.bold = v;
    }
    if let Some(v) = f.italic {
        x.italic = v;
    }
    if let Some(v) = f.underline {
        x.underline = v;
    }
    if let Some(v) = &f.url {
        x.url = std::rc::Rc::from(v.as_str());
    }
    if let Some(v) = &f.target {
        x.target = std::rc::Rc::from(v.as_str());
    }
    if let Some(a) = f.align.as_deref().and_then(crate::text::Align::parse) {
        x.align = a;
    }
    let px = |v: Option<f64>, out: &mut f32| {
        if let Some(v) = v.filter(|v| v.is_finite()) {
            *out = v as f32;
        }
    };
    px(f.left_margin, &mut x.left_margin);
    px(f.right_margin, &mut x.right_margin);
    px(f.indent, &mut x.indent);
    px(f.leading, &mut x.leading);
    px(f.block_indent, &mut x.block_indent);
    px(f.letter_spacing, &mut x.letter_spacing);
    if let Some(v) = f.bullet {
        x.bullet = v;
    }
    if let Some(v) = f.kerning {
        x.kerning = v;
    }
    if let Some(t) = &f.tab_stops {
        x.tab_stops = t.iter().map(|v| *v as f32).collect::<Vec<f32>>().into();
    }
}

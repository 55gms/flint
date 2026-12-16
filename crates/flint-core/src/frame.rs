//! The frame cycle: timelines advancing, gotos, instantiation and removal,
//! and the script events they produce (AVM1's order, after Ruffle's notes:
//! clips run newest first; a new clip queues its load event and first
//! frame's actions as it is placed; frame actions queue as frames are
//! entered).

use std::rc::Rc;

use crate::bitmap::ImageDecoder;
use crate::display::{BUTTON_DOWN, BUTTON_OVER, BUTTON_UP, ClipState, DisplayTree, Node, NodeId, NodeKind};
use crate::events::{ClipEvent, ScriptEvent};
use crate::geom::{ColorTransform, Matrix};
use crate::library::{ActionRef, Character, CharacterId, Library, SpriteDef, sibling};
use crate::timeline::{ClipActionRef, Depth, PlaceState, Placement};

/// Deepest sprite nesting instantiated (guards against self-containing
/// sprites).
const MAX_NESTING: u32 = 64;

/// Timeline depth `d` lives at `d - 16384` in the display list, so script
/// depths (0 and up) never meet timeline depths below 16384.
pub const TIMELINE_DEPTH_OFFSET: i32 = 16384;

/// Frames after one that waits for pictures whose pictures start decoding
/// with it (about a third of a second at 36 fps).
const DECODE_AHEAD: u16 = 12;

pub fn tl_depth(d: Depth) -> i32 {
    d as i32 - TIMELINE_DEPTH_OFFSET
}

/// Which of a frame's DoAction blocks to queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    All,
    Early,
    Late,
}

/// DoInitAction blocks of the root, run once each when the root first
/// reaches their frame.
#[derive(Debug, Default)]
pub struct InitActions {
    pub list: Vec<(u16, CharacterId, ActionRef)>,
    pub done: Vec<bool>,
}

/// The parts of the player a frame update touches, borrowed apart.
pub(crate) struct Ctx<'a> {
    pub tree: &'a mut DisplayTree,
    pub lib: &'a Library,
    pub root: &'a SpriteDef,
    pub root_frames: u16,
    pub root_complete: bool,
    pub decoder: &'a mut dyn ImageDecoder,
    pub pending: &'a mut Vec<CharacterId>,
    pub nesting: u32,
    pub events: &'a mut Vec<ScriptEvent>,
    pub exec: &'a mut Vec<NodeId>,
    pub graveyard: &'a mut Vec<NodeId>,
    pub instances: &'a mut u32,
    pub init: &'a mut InitActions,
    pub version: u8,
    pub sounds: &'a mut Vec<crate::audio::SoundCmd>,
}

impl Ctx<'_> {
    fn sprite(&self, id: CharacterId) -> Option<Rc<SpriteDef>> {
        match self.lib.get(id) {
            Some(Character::Sprite(s)) => Some(s.clone()),
            _ => None,
        }
    }

    /// (frames available, loops back at the end).
    fn frame_count(&self, st: &ClipState) -> (u16, bool) {
        if st.sprite == 0 {
            (self.root_frames, self.root_complete)
        } else {
            let s = self.sprite(st.sprite);
            (s.map(|s| s.frame_count.max(s.timeline.frames_loaded()).max(1)).unwrap_or(1), true)
        }
    }

    /// One clip's part of a frame: its enterFrame event, then its timeline
    /// moves on if it is playing.
    pub fn run_frame(&mut self, id: NodeId) {
        let Some(n) = self.tree.get(id) else {
            return;
        };
        if n.script.removed {
            return;
        }
        let NodeKind::Clip(st) = n.kind else {
            return;
        };
        self.clip_event(id, ClipEvent::EnterFrame);
        if st.playing {
            self.advance(id);
        }
    }

    /// Moves a playing clip one frame on (or back to frame 1 at the end).
    pub fn advance(&mut self, id: NodeId) {
        let Some(NodeKind::Clip(st)) = self.tree.get(id).map(|n| n.kind) else {
            return;
        };
        let (total, loops) = self.frame_count(&st);
        if st.frame < total {
            let next = st.frame + 1;
            self.frame_actions_part(id, next, Part::Early);
            self.goto_frame(id, next, true, false);
            self.frame_actions_part(id, next, Part::Late);
        } else if st.sprite == 0 && !self.root_complete {
            // Waiting for the next frame to load.
        } else if loops && total > 1 {
            self.goto_frame(id, 1, false, true);
        } else {
            self.set_playing(id, false);
        }
    }

    pub fn set_playing(&mut self, id: NodeId, playing: bool) {
        if let Some(n) = self.tree.get_mut(id) {
            if let NodeKind::Clip(st) = &mut n.kind {
                st.playing = playing;
            }
        }
    }

    /// A script goto: moves to `frame` (clamped to the loaded frames) and
    /// queues its actions. A goto to the current frame does nothing.
    pub fn goto(&mut self, id: NodeId, frame: u16, play: bool) {
        let Some(NodeKind::Clip(st)) = self.tree.get(id).map(|n| n.kind) else {
            return;
        };
        self.set_playing(id, play);
        let (total, _) = self.frame_count(&st);
        let frame = frame.clamp(1, total.max(1));
        if frame == st.frame {
            return;
        }
        self.goto_frame(id, frame, frame == st.frame + 1, true);
    }

    /// Queues frame `f`'s DoAction blocks (and, on the root, the
    /// DoInitAction blocks up to `f` that have not run).
    pub fn frame_actions(&mut self, id: NodeId, f: u16) {
        self.frame_actions_part(id, f, Part::All);
    }

    /// Part of `frame_actions`: the blocks tagged before the frame's first
    /// PlaceObject (with the init actions and the frame's sounds), or the
    /// rest.
    pub fn frame_actions_part(&mut self, id: NodeId, f: u16, part: Part) {
        let Some(NodeKind::Clip(st)) = self.tree.get(id).map(|n| n.kind) else {
            return;
        };
        let pick = |s: &SpriteDef| -> Vec<ActionRef> {
            let Some(a) = s.frame_actions.get(f as usize - 1) else {
                return Vec::new();
            };
            let early = (s.early_actions.get(f as usize - 1).copied().unwrap_or(0) as usize).min(a.len());
            match part {
                Part::All => a.clone(),
                Part::Early => a[..early].to_vec(),
                Part::Late => a[early..].to_vec(),
            }
        };
        let first = part != Part::Late;
        if st.sprite == 0 {
            let a = pick(self.root);
            if first {
                for i in 0..self.init.list.len() {
                    let (frame, _, r) = self.init.list[i];
                    if frame <= f && !self.init.done[i] {
                        self.init.done[i] = true;
                        self.events.push(ScriptEvent::Init { node: id, actions: r });
                    }
                }
            }
            if !a.is_empty() {
                self.events.push(ScriptEvent::Actions { node: id, actions: a, unload: false });
            }
            if part != Part::Early {
                let root = self.root;
                Self::frame_sounds(self.sounds, root, id, f);
            }
        } else if let Some(s) = self.sprite(st.sprite) {
            let a = pick(&s);
            if !a.is_empty() {
                self.events.push(ScriptEvent::Actions { node: id, actions: a, unload: false });
            }
            if part != Part::Early {
                Self::frame_sounds(self.sounds, &s, id, f);
            }
        }
    }

    /// Queues frame `f`'s StartSound tags and stream block.
    pub fn frame_sounds(out: &mut Vec<crate::audio::SoundCmd>, s: &SpriteDef, node: NodeId, f: u16) {
        use crate::audio::SoundCmd;
        if let Some(list) = s.frame_sounds.get(f as usize - 1) {
            for (id, info) in list {
                out.push(SoundCmd::Event { node, id: *id, info: info.clone() });
            }
        }
        if s.stream.as_ref().is_some_and(|st| st.has_block(f)) {
            out.push(SoundCmd::Stream { node, sprite: s.id, frame: f });
        }
    }

    /// Queues a clip event: matching onClipEvent blocks (SWF 5+), then the
    /// handler method (SWF 6+).
    pub fn clip_event(&mut self, id: NodeId, ev: ClipEvent) {
        let Some(n) = self.tree.get(id) else {
            return;
        };
        if !matches!(n.kind, NodeKind::Clip(_)) {
            return;
        }
        let unload = ev == ClipEvent::Unload;
        if self.version >= 5 {
            if let Some(ca) = &n.script.clip_actions {
                let blocks: Vec<ActionRef> = ca.iter().filter(|a| ev.matches(a)).map(|a| a.actions).collect();
                if !blocks.is_empty() {
                    self.events.push(ScriptEvent::Actions { node: id, actions: blocks, unload });
                }
            }
        }
        if self.version >= 6 {
            if let Some(name) = ev.method() {
                self.events.push(ScriptEvent::Method { node: id, name, unload });
            }
        }
    }

    /// Puts clip `id` on `frame`. `sequential` (one frame forward) only
    /// visits the depths that change; otherwise the whole list is diffed.
    /// With `actions` (a jump) the frame's own actions are queued too, in
    /// the order Ruffle's `run_goto` uses: after the children that came
    /// before this frame, ahead of those placed on it, wherever the
    /// DoAction tag stands. A child's load handler can thus read what the
    /// frame's script set.
    pub fn goto_frame(&mut self, id: NodeId, frame: u16, sequential: bool, actions: bool) {
        let Some(NodeKind::Clip(mut st)) = self.tree.get(id).map(|n| n.kind) else {
            return;
        };
        st.frame = frame;
        if let Some(n) = self.tree.get_mut(id) {
            n.kind = NodeKind::Clip(st);
        }
        let holder;
        let tl = if st.sprite == 0 {
            &self.root.timeline
        } else {
            match self.sprite(st.sprite) {
                Some(s) => {
                    holder = s;
                    &holder.timeline
                }
                None => return,
            }
        };
        let mut todo: Vec<(Depth, Option<Placement>)> = if sequential {
            let depths: Vec<Depth> = tl.changes_at(frame).to_vec();
            depths.into_iter().map(|d| (d, tl.placement_at(d, frame))).collect()
        } else {
            let wanted: Vec<(Depth, Placement)> = tl.state_at(frame).collect();
            let stale: Vec<NodeId> = self
                .tree
                .get(id)
                .map(|n| {
                    n.children
                        .iter()
                        .filter(|(d, _)| !wanted.iter().any(|(w, _)| tl_depth(*w) == **d))
                        .map(|(_, c)| *c)
                        .collect()
                })
                .unwrap_or_default();
            for c in stale {
                if self.tree.get(c).is_some_and(|n| n.placed_by_timeline) {
                    self.remove_node(c);
                }
            }
            wanted.into_iter().map(|(d, p)| (d, Some(p))).collect()
        };
        if actions {
            let (now, before): (Vec<_>, Vec<_>) = todo.into_iter().partition(|(_, p)| p.as_ref().is_some_and(|p| p.start >= frame));
            // What the new children replace goes first.
            for (d, p) in &now {
                let Some(e) = self.tree.child_at(id, tl_depth(*d)) else {
                    continue;
                };
                let start = p.as_ref().map(|p| p.start);
                if self.tree.get(e).is_some_and(|n| n.placed_by_timeline && Some(n.place_frame) != start) {
                    self.remove_node(e);
                }
            }
            for (d, p) in before {
                self.apply_depth(id, d, p);
            }
            self.frame_actions(id, frame);
            todo = now;
        }
        let waiting = self.pending.len();
        for (d, p) in todo {
            self.apply_depth(id, d, p);
        }
        if self.pending.len() > waiting {
            self.decode_ahead(st.sprite, frame);
        }
    }

    /// A frame waits for pictures: starts decoding those of the frames
    /// after it too, so an animation drawn as one JPEG per frame (Bloxorz's
    /// rolling block) waits once for them all to decode side by side, not
    /// once per frame, which slowed it and could time out into frames
    /// drawn without their pictures.
    fn decode_ahead(&mut self, sprite: CharacterId, frame: u16) {
        let holder;
        let tl = if sprite == 0 {
            &self.root.timeline
        } else {
            match self.sprite(sprite) {
                Some(s) => {
                    holder = s;
                    &holder.timeline
                }
                None => return,
            }
        };
        let last = frame.saturating_add(DECODE_AHEAD).min(tl.frames_loaded());
        let mut chars: Vec<CharacterId> = Vec::new();
        for f in frame.saturating_add(1)..=last {
            for d in tl.changes_at(f) {
                if let Some(p) = tl.placement_at(*d, f) {
                    if !chars.contains(&p.character) {
                        chars.push(p.character);
                    }
                }
            }
        }
        for c in chars {
            self.decode_deps(c, false, 0);
        }
    }

    fn apply_depth(&mut self, parent: NodeId, depth: Depth, p: Option<Placement>) {
        let existing = self.tree.child_at(parent, tl_depth(depth));
        match (existing, p) {
            (Some(e), None) => {
                if self.tree.get(e).is_some_and(|n| n.placed_by_timeline) {
                    self.remove_node(e);
                }
            }
            (Some(e), Some(p)) => {
                let (by_tl, same) = match self.tree.get(e) {
                    Some(n) => (n.placed_by_timeline, n.place_frame == p.start),
                    None => (false, false),
                };
                if !by_tl {
                    return;
                }
                if same {
                    self.update(e, &p);
                } else {
                    self.remove_node(e);
                    self.create(parent, tl_depth(depth), p.character, &p.state, p.start, true, Some(p.clip_actions.clone()));
                }
            }
            (None, Some(p)) => {
                self.create(parent, tl_depth(depth), p.character, &p.state, p.start, true, Some(p.clip_actions.clone()));
            }
            (None, None) => {}
        }
    }

    /// Brings a timeline instance up to its placement.
    pub fn update(&mut self, id: NodeId, p: &Placement) {
        let lib = self.lib;
        let Some(n) = self.tree.get_mut(id) else {
            return;
        };
        let mut changed = apply_state(n, &p.state, false);
        if n.kind.character() != p.character {
            // Replace: graphics swap their character and keep the instance.
            let kind = match (n.kind, lib.get(p.character)) {
                (NodeKind::Shape(_) | NodeKind::Morph(_) | NodeKind::Bitmap(_) | NodeKind::Text(_), Some(c)) => match c {
                    Character::Shape(_) => Some(NodeKind::Shape(p.character)),
                    Character::Morph(_) => Some(NodeKind::Morph(p.character)),
                    Character::Bitmap(_) => Some(NodeKind::Bitmap(p.character)),
                    Character::Text(_) => Some(NodeKind::Text(p.character)),
                    _ => None,
                },
                _ => None,
            };
            if let Some(k) = kind {
                n.kind = k;
                changed = true;
                self.request_images(k, p.character);
            }
        }
        if changed {
            self.tree.mark_dirty(id);
        }
    }

    /// Takes a node off the display list: unload events for it and every
    /// clip under it (children first), then it waits in the graveyard
    /// until the frame's scripts have run.
    pub fn remove_node(&mut self, id: NodeId) {
        self.unload_events(id);
        self.tree.detach(id);
        self.graveyard.push(id);
    }

    fn unload_events(&mut self, id: NodeId) {
        let kids: Vec<NodeId> = self.tree.children(id).collect();
        for k in kids {
            self.unload_events(k);
        }
        self.clip_event(id, ClipEvent::Unload);
    }

    /// Creates an instance of `character` at `depth` under `parent`; a
    /// clip runs its first frame at once.
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        &mut self,
        parent: NodeId,
        depth: i32,
        character: CharacterId,
        state: &PlaceState,
        start: u16,
        by_timeline: bool,
        clip_actions: Option<Rc<[ClipActionRef]>>,
    ) -> Option<NodeId> {
        let id = self.instantiate(parent, depth, character, state, start, by_timeline, clip_actions, None)?;
        self.first_frame(id, true);
        Some(id)
    }

    /// Makes the node only; `first_frame` runs it.
    #[allow(clippy::too_many_arguments)]
    pub fn instantiate(
        &mut self,
        parent: NodeId,
        depth: i32,
        character: CharacterId,
        state: &PlaceState,
        start: u16,
        by_timeline: bool,
        clip_actions: Option<Rc<[ClipActionRef]>>,
        symbol: Option<Rc<str>>,
    ) -> Option<NodeId> {
        let kind = match self.lib.get(character)? {
            Character::Shape(_) => NodeKind::Shape(character),
            Character::Morph(_) => NodeKind::Morph(character),
            Character::Bitmap(_) => NodeKind::Bitmap(character),
            Character::Text(_) => NodeKind::Text(character),
            Character::Sprite(_) => NodeKind::Clip(ClipState { sprite: character, frame: 0, playing: true }),
            Character::Button(_) => NodeKind::Button(character),
            Character::EditText(_) => NodeKind::EditText(character),
            _ => return None,
        };
        if matches!(kind, NodeKind::Clip(_) | NodeKind::Button(_)) && self.nesting >= MAX_NESTING {
            return None;
        }
        let mut node = Node::new(kind, depth);
        if let Some(Character::EditText(def)) = self.lib.get(character) {
            node.text = Some(Box::new(crate::text::TextField::from_def(def, self.lib)));
        }
        apply_state(&mut node, state, true);
        node.placed_by_timeline = by_timeline;
        node.place_frame = start;
        node.script.clip_actions = clip_actions.filter(|c| !c.is_empty());
        node.script.symbol = symbol;
        if node.name.is_none() && matches!(kind, NodeKind::Clip(_) | NodeKind::Button(_) | NodeKind::EditText(_)) {
            *self.instances += 1;
            node.name = Some(format!("instance{}", self.instances));
        }
        let id = self.tree.insert(parent, depth, node);
        self.request_images(kind, character);
        Some(id)
    }

    /// A new node's first frame: a clip queues its construction, its load
    /// event, then shows frame 1 and queues its actions; a button builds
    /// its up state.
    pub fn first_frame(&mut self, id: NodeId, events: bool) {
        let Some(kind) = self.tree.get(id).map(|n| n.kind) else {
            return;
        };
        match kind {
            NodeKind::Clip(_) => {
                self.exec.push(id);
                if events {
                    let (init, construct) = match self.tree.get(id).and_then(|n| n.script.clip_actions.clone()) {
                        Some(ca) => (
                            ca.iter().filter(|a| ClipEvent::Initialize.matches(a)).map(|a| a.actions).collect(),
                            ca.iter().filter(|a| ClipEvent::Construct.matches(a)).map(|a| a.actions).collect(),
                        ),
                        None => (Vec::new(), Vec::new()),
                    };
                    self.events.push(ScriptEvent::Created { node: id, init, construct });
                }
                self.clip_event(id, ClipEvent::Load);
                self.nesting += 1;
                self.frame_actions_part(id, 1, Part::Early);
                self.goto_frame(id, 1, false, false);
                self.nesting -= 1;
                self.frame_actions_part(id, 1, Part::Late);
                if let Some(n) = self.tree.get_mut(id) {
                    n.script.initialized = true;
                }
            }
            NodeKind::Button(b) => {
                self.nesting += 1;
                self.build_button(id, b, BUTTON_UP);
                self.nesting -= 1;
                if events {
                    self.events.push(ScriptEvent::Created { node: id, init: Vec::new(), construct: Vec::new() });
                }
            }
            NodeKind::EditText(_) => {
                if events {
                    self.events.push(ScriptEvent::Created { node: id, init: Vec::new(), construct: Vec::new() });
                }
            }
            _ => {}
        }
    }

    /// Shows a button's state: records in that state become its children
    /// (a child already showing the same character at its depth stays).
    pub fn build_button(&mut self, id: NodeId, button: CharacterId, state: u8) {
        let Some(Character::Button(b)) = self.lib.get(button) else {
            return;
        };
        let b = b.clone();
        if let Some(n) = self.tree.get_mut(id) {
            n.script.button_state = state;
        }
        let flag = match state {
            BUTTON_OVER => flint_swf::tags::button::BUTTON_STATE_OVER,
            BUTTON_DOWN => flint_swf::tags::button::BUTTON_STATE_DOWN,
            _ => flint_swf::tags::button::BUTTON_STATE_UP,
        };
        let wanted: Vec<&flint_swf::ButtonRecord> = b.records.iter().filter(|r| r.states & flag != 0).collect();
        let existing: Vec<(i32, NodeId)> = self.tree.get(id).map(|n| n.children.iter().map(|(d, c)| (*d, *c)).collect()).unwrap_or_default();
        for (d, c) in existing {
            let keep = wanted.iter().any(|r| tl_depth(r.depth) == d && self.tree.get(c).is_some_and(|n| n.kind.character() == sibling(button, r.id)));
            if !keep {
                self.remove_node(c);
            }
        }
        for r in wanted {
            let mut st = PlaceState { matrix: Matrix::from_swf(&r.matrix), ..PlaceState::default() };
            if let Some(c) = r.color_transform.as_ref() {
                st.cxform = ColorTransform::from_swf(c);
            } else if let Some(c) = b.cxform {
                st.cxform = c;
            }
            if let Some(f) = &r.filters {
                st.filters = Rc::from(f.as_slice());
            }
            if let Some(m) = r.blend_mode {
                st.blend = m;
            }
            let d = tl_depth(r.depth);
            match self.tree.child_at(id, d) {
                Some(c) => {
                    if let Some(n) = self.tree.get_mut(c) {
                        if apply_state(n, &st, false) {
                            self.tree.mark_dirty(c);
                        }
                    }
                }
                None => {
                    self.create(id, d, sibling(button, r.id), &st, 0, false, None);
                }
            }
        }
    }

    /// Starts decoding the bitmaps a new or changed node draws.
    pub fn request_images(&mut self, kind: NodeKind, character: CharacterId) {
        if matches!(kind, NodeKind::Bitmap(_) | NodeKind::Shape(_) | NodeKind::Morph(_)) {
            self.decode_deps(character, true, 0);
        }
    }

    /// Starts decoding the pictures `character` (a bitmap, shape or morph)
    /// draws. With `wait`, the frame holds for those not in yet.
    /// A sprite (looking ahead only) counts its first frame's, `level`
    /// sprites deep.
    fn decode_deps(&mut self, character: CharacterId, wait: bool, level: u8) {
        let deps: Vec<CharacterId> = match self.lib.get(character) {
            Some(Character::Sprite(s)) if !wait && level < 2 => {
                let s = s.clone();
                for (_, p) in s.timeline.state_at(1) {
                    self.decode_deps(p.character, false, level + 1);
                }
                return;
            }
            Some(Character::Bitmap(_)) => vec![character],
            Some(Character::Shape(s)) => s.bitmap_deps.to_vec(),
            Some(Character::Morph(m)) => m
                .fills
                .iter()
                .filter_map(|(f, _)| match f {
                    flint_swf::FillStyle::Bitmap { id, .. } => Some(sibling(character, *id)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        for id in deps {
            if !wait {
                if let Some(b) = self.lib.bitmap(id) {
                    b.prefetch(self.decoder);
                }
                continue;
            }
            if let Some(b) = self.lib.bitmap(id) {
                if !b.prefetch(self.decoder) && !self.pending.contains(&id) {
                    self.pending.push(id);
                }
            }
        }
    }
}

/// Copies a placement's state onto a node; true if anything changed. A
/// node a script has transformed keeps its matrix, colour and the rest.
pub fn apply_state(n: &mut Node, s: &PlaceState, initial: bool) -> bool {
    let mut changed = false;
    macro_rules! set {
        ($field:ident, $v:expr) => {{
            let v = $v;
            if n.$field != v {
                n.$field = v;
                changed = true;
            }
        }};
    }
    if !n.script.transformed {
        if n.matrix != s.matrix {
            n.script.xform = None;
        }
        set!(matrix, s.matrix);
        set!(cxform, s.cxform);
        set!(ratio, s.ratio);
        set!(blend, s.blend);
        set!(cache_as_bitmap, s.cache_as_bitmap);
        if n.filters.as_slice() != &*s.filters {
            n.filters = s.filters.to_vec();
            changed = true;
        }
    }
    set!(clip_depth, s.clip_depth.map(tl_depth));
    if initial {
        set!(visible, s.visible);
    }
    let name = s.name.as_deref();
    if name.is_some() && n.name.as_deref() != name {
        n.name = name.map(str::to_string);
        changed = true;
    }
    changed
}

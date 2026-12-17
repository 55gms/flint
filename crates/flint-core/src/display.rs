//! The display tree: an arena of nodes addressed by generational ids.

use std::collections::BTreeMap;

use flint_swf::{BlendMode, Filter};

use crate::geom::{ColorTransform, Matrix};
use crate::library::CharacterId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId {
    pub index: u32,
    pub generation: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipState {
    /// 0 is the root timeline.
    pub sprite: CharacterId,
    /// 1-based; 0 before the first frame is shown.
    pub frame: u16,
    pub playing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Shape(CharacterId),
    Morph(CharacterId),
    Bitmap(CharacterId),
    Text(CharacterId),
    Clip(ClipState),
    /// A button showing its up state (children are its up records). Plan 3
    /// adds the other states and input.
    Button(CharacterId),
    /// A dynamic or input text field; drawn from plan 3 on.
    EditText(CharacterId),
}

impl NodeKind {
    pub fn character(&self) -> CharacterId {
        match *self {
            NodeKind::Shape(c)
            | NodeKind::Morph(c)
            | NodeKind::Bitmap(c)
            | NodeKind::Text(c)
            | NodeKind::Button(c)
            | NodeKind::EditText(c) => c,
            NodeKind::Clip(s) => s.sprite,
        }
    }
}

/// `_xscale`, `_yscale` (fractions), `_rotation` and skew (radians) as a
/// script last set or read them, so repeated sets do not drift the way a
/// decomposed matrix would.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xform {
    pub sx: f64,
    pub sy: f64,
    pub rot: f64,
    pub skew: f64,
}

/// Button states (the record flags).
pub const BUTTON_UP: u8 = 0x01;
pub const BUTTON_OVER: u8 = 0x02;
pub const BUTTON_DOWN: u8 = 0x04;

/// Script-visible state of a display object.
#[derive(Debug, Clone, Default)]
pub struct ScriptState {
    /// Its first frame (and load event) has run.
    pub initialized: bool,
    /// Taken off the display list this frame; freed once its unload
    /// handlers have run.
    pub removed: bool,
    /// A script moved, scaled, rotated or recoloured it: timeline
    /// placements no longer change those.
    pub transformed: bool,
    pub xform: Option<Xform>,
    /// onClipEvent handlers from its PlaceObject.
    pub clip_actions: Option<std::rc::Rc<[crate::timeline::ClipActionRef]>>,
    /// The export name it was attached by (attachMovie), for registerClass.
    pub symbol: Option<std::rc::Rc<str>>,
    /// Buttons: the state shown (BUTTON_UP / OVER / DOWN).
    pub button_state: u8,
    /// MovieClip.enabled / Button.enabled.
    pub disabled: bool,
    /// setMask: this node is a mask (not drawn itself).
    pub is_mask: bool,
    /// setMask: the node masking this one.
    pub masked_by: Option<NodeId>,
    /// The drawing API's shape, drawn under the children.
    pub drawing: Option<Box<crate::drawing::Drawing>>,
    /// The clip's movie (0: the root SWF).
    pub swf: u32,
    /// ActionScript 3's side of the node.
    #[cfg(feature = "avm2")]
    pub as3: Option<Box<crate::avm2::As3>>,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub kind: NodeKind,
    pub depth: i32,
    pub matrix: Matrix,
    pub cxform: ColorTransform,
    pub ratio: u16,
    pub name: Option<String>,
    pub clip_depth: Option<i32>,
    pub filters: Vec<Filter>,
    pub blend: BlendMode,
    pub visible: bool,
    pub cache_as_bitmap: bool,
    /// scrollRect, in the node's twips: what shows, at its origin.
    pub scroll: Option<crate::geom::Bounds>,
    pub placed_by_timeline: bool,
    pub parent: Option<NodeId>,
    pub children: BTreeMap<i32, NodeId>,
    /// AS3 containers: every child in drawing order (`children` then only
    /// holds the ones a timeline placed, by depth).
    pub list: Option<Vec<NodeId>>,
    /// The frame the timeline span that placed it starts (its identity at
    /// its depth); 0 when not placed by a timeline.
    pub place_frame: u16,
    /// Set when the node or anything under it changed since a cached layer
    /// of it was drawn.
    pub dirty: bool,
    /// The AS3 frame cycle may have something to do in it or under it: any
    /// change sets this here and on every ancestor, and the cycle clears it
    /// where it finds nothing left.
    pub unsettled: bool,
    /// The button it is a state of, which has no link to a hidden one.
    pub holder: Option<NodeId>,
    /// What its cached layer was drawn with: device matrix, colour
    /// transform and the player's image epoch.
    pub cached: Option<(Matrix, ColorTransform, u32)>,
    pub script: ScriptState,
    /// Dynamic and input text fields' state.
    pub text: Option<Box<crate::text::TextField>>,
}

impl Node {
    /// The node's matrix for what is in it: scrolled by its scrollRect.
    pub fn inner_matrix(&self) -> Matrix {
        match &self.scroll {
            Some(r) => self.matrix.mul(&Matrix::translate(-r.x0, -r.y0)),
            None => self.matrix,
        }
    }

    /// The children in drawing order, back to front.
    pub fn kids(&self) -> Kids<'_> {
        match &self.list {
            Some(l) => Kids::List(l.iter()),
            None => Kids::Map(self.children.values()),
        }
    }

    pub fn new(kind: NodeKind, depth: i32) -> Node {
        Node {
            kind,
            depth,
            matrix: Matrix::IDENTITY,
            cxform: ColorTransform::IDENTITY,
            ratio: 0,
            name: None,
            clip_depth: None,
            filters: Vec::new(),
            blend: BlendMode::Normal,
            visible: true,
            cache_as_bitmap: false,
            scroll: None,
            placed_by_timeline: false,
            parent: None,
            children: BTreeMap::new(),
            list: None,
            place_frame: 0,
            dirty: true,
            unsettled: true,
            holder: None,
            cached: None,
            script: ScriptState { button_state: BUTTON_UP, ..ScriptState::default() },
            text: None,
        }
    }

    /// Drawn into an offscreen layer (filters, a blend mode or cacheAsBitmap).
    pub fn needs_layer(&self) -> bool {
        !self.filters.is_empty() || self.blend != BlendMode::Normal || self.cache_as_bitmap
    }
}

/// See `Node::kids`.
#[derive(Clone)]
pub enum Kids<'a> {
    List(std::slice::Iter<'a, NodeId>),
    Map(std::collections::btree_map::Values<'a, i32, NodeId>),
}

impl Iterator for Kids<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        match self {
            Kids::List(i) => i.next().copied(),
            Kids::Map(i) => i.next().copied(),
        }
    }
}

impl DoubleEndedIterator for Kids<'_> {
    fn next_back(&mut self) -> Option<NodeId> {
        match self {
            Kids::List(i) => i.next_back().copied(),
            Kids::Map(i) => i.next_back().copied(),
        }
    }
}

#[derive(Debug)]
struct Slot {
    generation: u32,
    node: Option<Node>,
}

#[derive(Debug)]
pub struct DisplayTree {
    slots: Vec<Slot>,
    free: Vec<u32>,
    root: NodeId,
    live: usize,
    pub dirty: bool,
}

impl DisplayTree {
    /// A tree whose root is `root`.
    pub fn new(root: Node) -> DisplayTree {
        let mut t = DisplayTree { slots: Vec::new(), free: Vec::new(), root: NodeId { index: 0, generation: 0 }, live: 0, dirty: true };
        t.root = t.alloc(root);
        t
    }

    fn alloc(&mut self, node: Node) -> NodeId {
        self.dirty = true;
        self.live += 1;
        if let Some(i) = self.free.pop() {
            let s = &mut self.slots[i as usize];
            s.node = Some(node);
            NodeId { index: i, generation: s.generation }
        } else {
            self.slots.push(Slot { generation: 0, node: Some(node) });
            NodeId { index: self.slots.len() as u32 - 1, generation: 0 }
        }
    }

    #[cfg(feature = "avm2")]
    pub(crate) fn replace_root(&mut self, root: NodeId) -> NodeId {
        self.dirty = true;
        std::mem::replace(&mut self.root, root)
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        let s = self.slots.get(id.index as usize)?;
        if s.generation != id.generation {
            return None;
        }
        s.node.as_ref()
    }

    /// A node to change: the frame cycle will look at it again.
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.dirty = true;
        self.unsettle(id);
        self.get_quietly(id)
    }

    /// Notes that the frame cycle has to look at a node.
    pub fn unsettle(&mut self, id: NodeId) {
        let mut cur = Some(id);
        while let Some(n) = cur.and_then(|c| self.get_quietly(c)) {
            if n.unsettled {
                break;
            }
            n.unsettled = true;
            cur = n.parent.or(n.holder);
        }
    }

    /// A node to change in ways the frame cycle does not care about.
    pub fn get_quietly(&mut self, id: NodeId) -> Option<&mut Node> {
        let s = self.slots.get_mut(id.index as usize)?;
        if s.generation != id.generation {
            return None;
        }
        s.node.as_mut()
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    /// Children in drawing order.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.get(id).into_iter().flat_map(|n| n.kids())
    }

    pub fn child_at(&self, id: NodeId, depth: i32) -> Option<NodeId> {
        self.get(id)?.children.get(&depth).copied()
    }

    /// Inserts `node` under `parent` at `depth`, removing whatever was there.
    pub fn insert(&mut self, parent: NodeId, depth: i32, mut node: Node) -> NodeId {
        if let Some(old) = self.child_at(parent, depth) {
            self.remove(old);
        }
        node.depth = depth;
        node.parent = Some(parent);
        let id = self.alloc(node);
        if let Some(p) = self.get_mut(parent) {
            p.children.insert(depth, id);
        }
        self.mark_dirty(parent);
        id
    }

    /// A node on no list yet.
    pub fn add_orphan(&mut self, node: Node) -> NodeId {
        self.alloc(node)
    }

    /// Puts a node on an ordered list (`Node::list`) at position `at`.
    pub fn link(&mut self, parent: NodeId, id: NodeId, at: usize) {
        if let Some(p) = self.get_mut(parent) {
            let l = p.list.get_or_insert_with(Vec::new);
            l.insert(at.min(l.len()), id);
        }
        if let Some(n) = self.get_mut(id) {
            n.parent = Some(parent);
        }
        self.mark_dirty(parent);
    }

    /// Takes a node off its parent; it and its subtree live on alone.
    pub fn unlink(&mut self, id: NodeId) {
        let Some((Some(parent), depth)) = self.get(id).map(|n| (n.parent, n.depth)) else {
            return;
        };
        self.mark_dirty(parent);
        self.off_lists(parent, depth, id);
        if let Some(n) = self.get_mut(id) {
            n.parent = None;
        }
    }

    fn off_lists(&mut self, parent: NodeId, depth: i32, id: NodeId) {
        if let Some(p) = self.get_mut(parent) {
            if p.children.get(&depth) == Some(&id) {
                p.children.remove(&depth);
            }
            if let Some(l) = p.list.as_mut() {
                l.retain(|c| *c != id);
            }
        }
    }

    /// Frees one node, whose children are someone else's concern.
    pub fn free_one(&mut self, id: NodeId) {
        self.unlink(id);
        let Some(s) = self.slots.get_mut(id.index as usize) else {
            return;
        };
        if s.generation == id.generation && s.node.take().is_some() {
            s.generation = s.generation.wrapping_add(1);
            self.free.push(id.index);
            self.live -= 1;
        }
    }

    /// Takes a node off its parent's list but keeps it (and its subtree)
    /// alive, marked removed, until `remove` frees it.
    pub fn detach(&mut self, id: NodeId) {
        let Some(node) = self.get(id) else {
            return;
        };
        let parent = node.parent;
        let depth = node.depth;
        if let Some(p) = parent {
            self.off_lists(p, depth, id);
            self.mark_dirty(p);
        }
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            if let Some(node) = self.get_mut(n) {
                node.script.removed = true;
                stack.extend(node.kids());
            }
        }
    }

    /// Moves a child to another depth of the same parent (swapDepths); a
    /// node already there takes the old depth.
    pub fn move_depth(&mut self, id: NodeId, depth: i32) {
        let Some(n) = self.get(id) else {
            return;
        };
        // A removed node keeps its parent for its unload handlers only.
        if n.script.removed {
            return;
        }
        let Some(parent) = n.parent else {
            return;
        };
        let old = n.depth;
        if old == depth {
            return;
        }
        let other = self.child_at(parent, depth);
        if let Some(p) = self.get_mut(parent) {
            p.children.remove(&old);
            p.children.insert(depth, id);
            if let Some(o) = other {
                p.children.insert(old, o);
            }
        }
        if let Some(n) = self.get_mut(id) {
            n.depth = depth;
        }
        if let Some(o) = other {
            if let Some(n) = self.get_mut(o) {
                n.depth = old;
            }
        }
        self.mark_dirty(parent);
    }

    /// Every live node id (tools).
    pub fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.node.is_some())
            .map(|(i, s)| NodeId { index: i as u32, generation: s.generation })
    }

    /// Removes a node and everything under it.
    pub fn remove(&mut self, id: NodeId) {
        let Some(node) = self.get(id) else {
            return;
        };
        let parent = node.parent;
        let depth = node.depth;
        if let Some(p) = parent {
            self.off_lists(p, depth, id);
            self.mark_dirty(p);
        }
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            let s = &mut self.slots[n.index as usize];
            if s.generation != n.generation {
                continue;
            }
            if let Some(node) = s.node.take() {
                stack.extend(node.kids());
                s.generation = s.generation.wrapping_add(1);
                self.free.push(n.index);
                self.live -= 1;
            }
        }
    }

    /// Marks a node and its ancestors as changed.
    pub fn mark_dirty(&mut self, id: NodeId) {
        self.dirty = true;
        let mut cur = Some(id);
        while let Some(c) = cur {
            match self.get_quietly(c) {
                Some(n) => {
                    n.dirty = true;
                    cur = n.parent;
                }
                None => break,
            }
        }
    }
}

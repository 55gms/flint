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
    pub placed_by_timeline: bool,
    pub parent: Option<NodeId>,
    pub children: BTreeMap<i32, NodeId>,
    /// The frame the timeline span that placed it starts (its identity at
    /// its depth); 0 when not placed by a timeline.
    pub place_frame: u16,
    /// Set when the node or anything under it changed since a cached layer
    /// of it was drawn.
    pub dirty: bool,
    /// What its cached layer was drawn with: device matrix, colour
    /// transform and the player's image epoch.
    pub cached: Option<(Matrix, ColorTransform, u32)>,
}

impl Node {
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
            placed_by_timeline: false,
            parent: None,
            children: BTreeMap::new(),
            place_frame: 0,
            dirty: true,
            cached: None,
        }
    }

    /// Drawn into an offscreen layer (filters, a blend mode or cacheAsBitmap).
    pub fn needs_layer(&self) -> bool {
        !self.filters.is_empty() || self.blend != BlendMode::Normal || self.cache_as_bitmap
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
}

impl DisplayTree {
    /// A tree whose root is `root`.
    pub fn new(root: Node) -> DisplayTree {
        let mut t = DisplayTree { slots: Vec::new(), free: Vec::new(), root: NodeId { index: 0, generation: 0 }, live: 0 };
        t.root = t.alloc(root);
        t
    }

    fn alloc(&mut self, node: Node) -> NodeId {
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

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let s = self.slots.get_mut(id.index as usize)?;
        if s.generation != id.generation {
            return None;
        }
        s.node.as_mut()
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.get(id).is_some()
    }

    /// Children in depth order.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.get(id).into_iter().flat_map(|n| n.children.values().copied())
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

    /// Removes a node and everything under it.
    pub fn remove(&mut self, id: NodeId) {
        let Some(node) = self.get(id) else {
            return;
        };
        let parent = node.parent;
        let depth = node.depth;
        if let Some(p) = parent {
            if let Some(pn) = self.get_mut(p) {
                if pn.children.get(&depth) == Some(&id) {
                    pn.children.remove(&depth);
                }
            }
            self.mark_dirty(p);
        }
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            let s = &mut self.slots[n.index as usize];
            if s.generation != n.generation {
                continue;
            }
            if let Some(node) = s.node.take() {
                stack.extend(node.children.values().copied());
                s.generation = s.generation.wrapping_add(1);
                self.free.push(n.index);
                self.live -= 1;
            }
        }
    }

    /// Marks a node and its ancestors as changed.
    pub fn mark_dirty(&mut self, id: NodeId) {
        let mut cur = Some(id);
        while let Some(c) = cur {
            match self.get_mut(c) {
                Some(n) => {
                    n.dirty = true;
                    cur = n.parent;
                }
                None => break,
            }
        }
    }
}

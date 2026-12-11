//! Hidden classes: objects built by adding the same names in the same order
//! share one shape, which maps each name to a slot. Transitions are cached.

use std::collections::HashMap;

use crate::atom::{Atom, Atoms};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShapeId(pub u32);

struct ShapeData {
    keys: Vec<Atom>,
    exact: HashMap<Atom, u32>,
    /// Folded name to the first slot whose name folds to it.
    folded: HashMap<Atom, u32>,
    transitions: HashMap<Atom, ShapeId>,
}

pub struct Shapes {
    shapes: Vec<ShapeData>,
}

impl Default for Shapes {
    fn default() -> Self {
        Shapes::new()
    }
}

impl Shapes {
    pub fn new() -> Shapes {
        Shapes {
            shapes: vec![ShapeData {
                keys: Vec::new(),
                exact: HashMap::new(),
                folded: HashMap::new(),
                transitions: HashMap::new(),
            }],
        }
    }

    pub fn root() -> ShapeId {
        ShapeId(0)
    }

    /// The shape after adding `key` to `s` (cached).
    pub fn with_added(&mut self, s: ShapeId, key: Atom, atoms: &Atoms) -> ShapeId {
        if let Some(t) = self.shapes[s.0 as usize].transitions.get(&key) {
            return *t;
        }
        let base = &self.shapes[s.0 as usize];
        let mut keys = base.keys.clone();
        let mut exact = base.exact.clone();
        let mut folded = base.folded.clone();
        let slot = keys.len() as u32;
        keys.push(key);
        exact.insert(key, slot);
        folded.entry(atoms.fold(key)).or_insert(slot);
        let id = ShapeId(self.shapes.len() as u32);
        self.shapes.push(ShapeData { keys, exact, folded, transitions: HashMap::new() });
        self.shapes[s.0 as usize].transitions.insert(key, id);
        id
    }

    #[inline]
    pub fn slot_of(&self, s: ShapeId, key: Atom) -> Option<u32> {
        self.shapes[s.0 as usize].exact.get(&key).copied()
    }

    /// The slot whose name folds to `folded` (case-insensitive lookup).
    #[inline]
    pub fn slot_of_folded(&self, s: ShapeId, folded: Atom) -> Option<u32> {
        self.shapes[s.0 as usize].folded.get(&folded).copied()
    }

    /// Names in insertion order (for-in order).
    pub fn keys(&self, s: ShapeId) -> &[Atom] {
        &self.shapes[s.0 as usize].keys
    }

    pub fn len(&self) -> usize {
        self.shapes.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }
}

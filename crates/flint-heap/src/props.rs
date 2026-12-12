//! Property storage for one object: slots shaped by a shared hidden class,
//! or, past `DICT_THRESHOLD` names or after a delete, a dictionary of its
//! own.

use std::collections::HashMap;

use crate::atom::{Atom, Atoms};
use crate::shape::{ShapeId, Shapes};

/// Most properties an object keeps in shaped mode.
pub const DICT_THRESHOLD: usize = 64;

#[derive(Debug, Clone)]
pub enum PropMap<V> {
    Shaped { shape: ShapeId, slots: Vec<V> },
    Dict { keys: Vec<Option<Atom>>, values: Vec<Option<V>>, exact: HashMap<Atom, u32>, folded: HashMap<Atom, u32>, live: usize },
}

impl<V> Default for PropMap<V> {
    fn default() -> Self {
        PropMap::Shaped { shape: Shapes::root(), slots: Vec::new() }
    }
}

impl<V> PropMap<V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The shape while shaped (for inline caches).
    #[inline]
    pub fn shape(&self) -> Option<ShapeId> {
        match self {
            PropMap::Shaped { shape, .. } => Some(*shape),
            PropMap::Dict { .. } => None,
        }
    }

    /// The slot holding `key`; with `case_insensitive` any name that folds
    /// to the same atom matches.
    #[inline]
    pub fn find(&self, shapes: &Shapes, atoms: &Atoms, key: Atom, case_insensitive: bool) -> Option<u32> {
        match self {
            PropMap::Shaped { shape, .. } => {
                if case_insensitive {
                    shapes.slot_of(*shape, key).or_else(|| shapes.slot_of_folded(*shape, atoms.fold(key)))
                } else {
                    shapes.slot_of(*shape, key)
                }
            }
            PropMap::Dict { exact, folded, .. } => {
                let s = exact.get(&key).copied();
                if s.is_none() && case_insensitive { folded.get(&atoms.fold(key)).copied() } else { s }
            }
        }
    }

    #[inline]
    pub fn slot(&self, i: u32) -> Option<&V> {
        match self {
            PropMap::Shaped { slots, .. } => slots.get(i as usize),
            PropMap::Dict { values, .. } => values.get(i as usize).and_then(|v| v.as_ref()),
        }
    }

    #[inline]
    pub fn slot_mut(&mut self, i: u32) -> Option<&mut V> {
        match self {
            PropMap::Shaped { slots, .. } => slots.get_mut(i as usize),
            PropMap::Dict { values, .. } => values.get_mut(i as usize).and_then(|v| v.as_mut()),
        }
    }

    pub fn get(&self, shapes: &Shapes, atoms: &Atoms, key: Atom, ci: bool) -> Option<&V> {
        let i = self.find(shapes, atoms, key, ci)?;
        self.slot(i)
    }

    pub fn get_mut(&mut self, shapes: &Shapes, atoms: &Atoms, key: Atom, ci: bool) -> Option<&mut V> {
        let i = self.find(shapes, atoms, key, ci)?;
        self.slot_mut(i)
    }

    /// Adds a new name (the caller checked it is absent). Returns its slot.
    pub fn add(&mut self, shapes: &mut Shapes, atoms: &Atoms, key: Atom, v: V) -> u32 {
        if let PropMap::Shaped { slots, .. } = self {
            if slots.len() >= DICT_THRESHOLD {
                self.to_dict(shapes, atoms);
            }
        }
        match self {
            PropMap::Shaped { shape, slots } => {
                *shape = shapes.with_added(*shape, key, atoms);
                slots.push(v);
                slots.len() as u32 - 1
            }
            PropMap::Dict { keys, values, exact, folded, live } => {
                let i = keys.len() as u32;
                keys.push(Some(key));
                values.push(Some(v));
                exact.insert(key, i);
                folded.entry(atoms.fold(key)).or_insert(i);
                *live += 1;
                i
            }
        }
    }

    fn to_dict(&mut self, shapes: &Shapes, atoms: &Atoms) {
        if matches!(self, PropMap::Dict { .. }) {
            return;
        }
        let PropMap::Shaped { shape, slots } = std::mem::take(self) else {
            return;
        };
        let names = shapes.keys(shape);
        let mut exact = HashMap::with_capacity(names.len());
        let mut folded = HashMap::with_capacity(names.len());
        for (i, k) in names.iter().enumerate() {
            exact.insert(*k, i as u32);
            folded.entry(atoms.fold(*k)).or_insert(i as u32);
        }
        let live = slots.len();
        *self = PropMap::Dict {
            keys: names.iter().map(|k| Some(*k)).collect(),
            values: slots.into_iter().map(Some).collect(),
            exact,
            folded,
            live,
        };
    }

    /// Removes the name at slot `i`; switches to dictionary mode.
    pub fn remove_slot(&mut self, shapes: &Shapes, atoms: &Atoms, i: u32) -> Option<V> {
        self.to_dict(shapes, atoms);
        let PropMap::Dict { keys, values, exact, folded, live } = self else {
            return None;
        };
        let key = keys.get_mut(i as usize)?.take()?;
        let v = values[i as usize].take();
        exact.remove(&key);
        *live -= 1;
        let f = atoms.fold(key);
        if folded.get(&f) == Some(&i) {
            folded.remove(&f);
            if let Some(j) = keys.iter().position(|k| k.is_some_and(|k| atoms.fold(k) == f)) {
                folded.insert(f, j as u32);
            }
        }
        // Compact when mostly holes.
        if keys.len() > 32 && *live * 2 < keys.len() {
            let mut nk = Vec::with_capacity(*live);
            let mut nv = Vec::with_capacity(*live);
            exact.clear();
            folded.clear();
            for (k, v) in keys.drain(..).zip(values.drain(..)) {
                if let (Some(k), Some(v)) = (k, v) {
                    let j = nk.len() as u32;
                    exact.insert(k, j);
                    folded.entry(atoms.fold(k)).or_insert(j);
                    nk.push(Some(k));
                    nv.push(Some(v));
                }
            }
            *keys = nk;
            *values = nv;
        }
        v
    }

    pub fn len(&self) -> usize {
        match self {
            PropMap::Shaped { slots, .. } => slots.len(),
            PropMap::Dict { live, .. } => *live,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// (name, slot) in insertion order.
    pub fn entries<'a>(&'a self, shapes: &'a Shapes) -> Box<dyn Iterator<Item = (Atom, u32)> + 'a> {
        match self {
            PropMap::Shaped { shape, .. } => {
                Box::new(shapes.keys(*shape).iter().enumerate().map(|(i, k)| (*k, i as u32)))
            }
            PropMap::Dict { keys, .. } => {
                Box::new(keys.iter().enumerate().filter_map(|(i, k)| k.map(|k| (k, i as u32))))
            }
        }
    }

    pub fn values_mut(&mut self) -> Box<dyn Iterator<Item = &mut V> + '_> {
        match self {
            PropMap::Shaped { slots, .. } => Box::new(slots.iter_mut()),
            PropMap::Dict { values, .. } => Box::new(values.iter_mut().flatten()),
        }
    }

    pub fn values(&self) -> Box<dyn Iterator<Item = &V> + '_> {
        match self {
            PropMap::Shaped { slots, .. } => Box::new(slots.iter()),
            PropMap::Dict { values, .. } => Box::new(values.iter().flatten()),
        }
    }
}

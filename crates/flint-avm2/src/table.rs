//! Class tables a subclass shares with its superclass.
//!
//! A game's thousands of symbol classes add a few properties each to the
//! hundreds they inherit, so a class keeps its own entries next to a
//! shared table of everything above it.

use crate::names::{Atom, FxMap};
use crate::object::Props;
use std::ops::Index;
use std::rc::Rc;

/// A list that starts with the inherited entries.
#[derive(Debug)]
pub struct Table<T> {
    base: Rc<Vec<T>>,
    own: Vec<T>,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Table { base: Rc::new(Vec::new()), own: Vec::new() }
    }
}

impl<T: Clone> Table<T> {
    #[inline]
    pub fn len(&self) -> usize {
        self.base.len() + self.own.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn get(&self, i: usize) -> Option<&T> {
        match self.base.get(i) {
            Some(x) => Some(x),
            None => self.own.get(i - self.base.len()),
        }
    }

    pub fn push(&mut self, x: T) {
        self.own.push(x);
    }

    pub fn set(&mut self, i: usize, x: T) {
        let n = self.base.len();
        if i < n {
            self.own = self.to_vec();
            self.base = Rc::default();
            self.own[i] = x;
        } else {
            self.own[i - n] = x;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.base.iter().chain(&self.own)
    }

    pub fn extend(&mut self, from: &Table<T>) {
        self.own.reserve_exact(from.len());
        self.own.extend(from.iter().cloned());
    }

    pub fn to_vec(&self) -> Vec<T> {
        let mut v = Vec::with_capacity(self.len());
        v.extend_from_slice(&self.base);
        v.extend_from_slice(&self.own);
        v
    }

    /// A table starting with everything in this one.
    pub fn child(&mut self) -> Table<T> {
        if !self.own.is_empty() {
            self.base = Rc::new(self.to_vec());
            self.own = Vec::new();
        }
        Table { base: Rc::clone(&self.base), own: Vec::new() }
    }

    pub fn shrink(&mut self) {
        self.own.shrink_to_fit();
    }
}

impl<T> Index<usize> for Table<T> {
    type Output = T;
    #[inline]
    fn index(&self, i: usize) -> &T {
        match self.base.get(i) {
            Some(x) => x,
            None => &self.own[i - self.base.len()],
        }
    }
}

/// Properties by local name; a class's own hide the inherited.
#[derive(Debug, Default)]
pub struct PropMap {
    base: Rc<FxMap<Atom, Props>>,
    own: FxMap<Atom, Props>,
}

impl PropMap {
    #[inline]
    pub fn get(&self, n: Atom) -> Option<&Props> {
        if !self.own.is_empty() {
            if let Some(p) = self.own.get(&n) {
                return Some(p);
            }
        }
        self.base.get(&n)
    }

    /// An entry to change: an inherited one becomes the class's own.
    pub fn get_mut(&mut self, n: Atom) -> Option<&mut Props> {
        if !self.own.contains_key(&n) {
            let p = self.base.get(&n)?.clone();
            self.own.insert(n, p);
        }
        self.own.get_mut(&n)
    }

    pub fn insert(&mut self, n: Atom, p: Props) {
        self.own.insert(n, p);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Atom, &Props)> {
        self.own.iter().chain(self.base.iter().filter(|e| !self.own.contains_key(e.0)))
    }

    pub fn keys(&self) -> impl Iterator<Item = &Atom> {
        self.iter().map(|e| e.0)
    }

    /// A map starting with everything in this one.
    pub fn child(&mut self) -> PropMap {
        if !self.own.is_empty() {
            let own = std::mem::take(&mut self.own);
            let all = Rc::make_mut(&mut self.base);
            all.reserve(own.len());
            all.extend(own);
        }
        PropMap { base: Rc::clone(&self.base), own: FxMap::default() }
    }

    pub fn shrink(&mut self) {
        self.own.shrink_to_fit();
    }
}

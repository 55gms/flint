//! Interned names. Every atom has a case-folded twin (itself when already
//! lower case) for SWF 6 and older, where names ignore case.

use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Atom(pub u32);

#[derive(Default)]
pub struct Atoms {
    strs: Vec<Rc<str>>,
    folded: Vec<Atom>,
    map: HashMap<Rc<str>, Atom>,
}

impl Atoms {
    pub fn new() -> Atoms {
        Atoms::default()
    }

    pub fn intern(&mut self, s: &str) -> Atom {
        if let Some(a) = self.map.get(s) {
            return *a;
        }
        let a = Atom(self.strs.len() as u32);
        let rc: Rc<str> = Rc::from(s);
        self.strs.push(rc.clone());
        self.folded.push(a);
        self.map.insert(rc, a);
        if s.chars().any(|c| c.is_uppercase()) {
            let f = self.intern(&s.to_lowercase());
            self.folded[a.0 as usize] = f;
        }
        a
    }

    /// The atom for `s` if it was interned.
    pub fn lookup(&self, s: &str) -> Option<Atom> {
        self.map.get(s).copied()
    }

    /// The lower-case twin.
    #[inline]
    pub fn fold(&self, a: Atom) -> Atom {
        self.folded[a.0 as usize]
    }

    #[inline]
    pub fn str(&self, a: Atom) -> &str {
        &self.strs[a.0 as usize]
    }

    /// The shared string (no copy).
    #[inline]
    pub fn rc(&self, a: Atom) -> &Rc<str> {
        &self.strs[a.0 as usize]
    }

    pub fn len(&self) -> usize {
        self.strs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.strs.is_empty()
    }
}

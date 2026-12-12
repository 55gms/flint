//! Flint's script heap, shared by AVM1 and (plan 4) AVM2: an arena of
//! objects addressed by `ObjRef`, a mark-sweep collector, interned names
//! (`Atom`) and hidden-class shapes for property storage.

mod atom;
mod props;
mod shape;

pub use atom::{Atom, Atoms};
pub use props::{PropMap, DICT_THRESHOLD};
pub use shape::{ShapeId, Shapes};

/// A reference to a heap object: the slot index in the low 24 bits and the
/// slot's generation in the high 8 (checked in debug builds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjRef(u32);

impl ObjRef {
    const INDEX_BITS: u32 = 24;
    const INDEX_MASK: u32 = (1 << Self::INDEX_BITS) - 1;

    fn new(index: u32, generation: u8) -> ObjRef {
        ObjRef(index & Self::INDEX_MASK | (generation as u32) << Self::INDEX_BITS)
    }

    pub fn index(self) -> usize {
        (self.0 & Self::INDEX_MASK) as usize
    }

    fn generation(self) -> u8 {
        (self.0 >> Self::INDEX_BITS) as u8
    }

    /// The raw bits (for hashing into tables outside the heap).
    pub fn bits(self) -> u32 {
        self.0
    }
}

/// Lists the objects a value refers to, for the collector.
pub trait Trace {
    fn trace(&self, out: &mut Vec<ObjRef>);
}

struct Slot<T> {
    generation: u8,
    marked: bool,
    value: Option<T>,
}

/// Fewest live objects before the collector bothers running.
const MIN_COLLECT: usize = 4096;

pub struct Heap<T: Trace> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    live: usize,
    /// Live objects the last collection left.
    after_last: usize,
}

impl<T: Trace> Default for Heap<T> {
    fn default() -> Self {
        Heap::new()
    }
}

impl<T: Trace> Heap<T> {
    pub fn new() -> Heap<T> {
        Heap { slots: Vec::new(), free: Vec::new(), live: 0, after_last: 0 }
    }

    pub fn alloc(&mut self, v: T) -> ObjRef {
        self.live += 1;
        if let Some(i) = self.free.pop() {
            let s = &mut self.slots[i as usize];
            s.value = Some(v);
            s.marked = false;
            ObjRef::new(i, s.generation)
        } else {
            let i = self.slots.len() as u32;
            assert!(i <= ObjRef::INDEX_MASK, "flint-heap: out of object slots");
            self.slots.push(Slot { generation: 0, marked: false, value: Some(v) });
            ObjRef::new(i, 0)
        }
    }

    #[inline]
    fn slot(&self, r: ObjRef) -> &Slot<T> {
        let s = &self.slots[r.index()];
        debug_assert_eq!(s.generation, r.generation(), "stale ObjRef {r:?}");
        s
    }

    #[inline]
    pub fn get(&self, r: ObjRef) -> &T {
        self.slot(r).value.as_ref().expect("flint-heap: freed object")
    }

    #[inline]
    pub fn get_mut(&mut self, r: ObjRef) -> &mut T {
        let s = &mut self.slots[r.index()];
        debug_assert_eq!(s.generation, r.generation(), "stale ObjRef {r:?}");
        s.value.as_mut().expect("flint-heap: freed object")
    }

    /// The object, or `None` if the reference is stale.
    pub fn try_get(&self, r: ObjRef) -> Option<&T> {
        let s = self.slots.get(r.index())?;
        if s.generation != r.generation() {
            return None;
        }
        s.value.as_ref()
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// True once the heap holds 1.5x what the last collection left.
    pub fn should_collect(&self) -> bool {
        self.live >= MIN_COLLECT.max(self.after_last + self.after_last / 2)
    }

    /// Frees everything not reachable from `roots`.
    pub fn collect(&mut self, roots: &[ObjRef]) {
        self.collect_with(roots, &mut |_, _| {});
    }

    /// `collect`, asking `visit` what else each live value keeps alive.
    pub fn collect_with(&mut self, roots: &[ObjRef], visit: &mut dyn FnMut(&T, &mut Vec<ObjRef>)) {
        let mut stack: Vec<ObjRef> = roots.to_vec();
        let mut out = Vec::new();
        while let Some(r) = stack.pop() {
            let Some(s) = self.slots.get_mut(r.index()) else {
                continue;
            };
            if s.marked || s.generation != r.generation() {
                continue;
            }
            let Some(v) = s.value.as_ref() else {
                continue;
            };
            s.marked = true;
            out.clear();
            v.trace(&mut out);
            visit(v, &mut out);
            stack.extend(out.iter().copied());
        }
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.value.is_none() {
                continue;
            }
            if s.marked {
                s.marked = false;
            } else {
                s.value = None;
                s.generation = s.generation.wrapping_add(1);
                self.free.push(i as u32);
                self.live -= 1;
            }
        }
        self.after_last = self.live;
    }
}

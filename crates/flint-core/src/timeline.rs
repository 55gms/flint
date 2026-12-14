//! Precomputed timelines. Each depth holds the spans during which one placed
//! instance lives there, with its keyframe changes, so the display list of
//! any frame comes from a lookup instead of replaying frames 1..N.

use std::collections::BTreeMap;
use std::rc::Rc;

use flint_swf::{BlendMode, Filter, PlaceAction, PlaceObject};

use crate::geom::{ColorTransform, Matrix};
use crate::library::{ActionRef, CharacterId, Library};

pub type Depth = u16;

/// `Span::end` of an instance not (yet) removed.
pub const OPEN: u16 = u16::MAX;

/// What a placed instance looks like at a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceState {
    pub matrix: Matrix,
    pub cxform: ColorTransform,
    pub ratio: u16,
    pub name: Option<Rc<str>>,
    pub clip_depth: Option<u16>,
    pub filters: Rc<[Filter]>,
    pub blend: BlendMode,
    pub visible: bool,
    pub cache_as_bitmap: bool,
}

impl Default for PlaceState {
    fn default() -> Self {
        PlaceState {
            matrix: Matrix::IDENTITY,
            cxform: ColorTransform::IDENTITY,
            ratio: 0,
            name: None,
            clip_depth: None,
            filters: Rc::from(Vec::new()),
            blend: BlendMode::Normal,
            visible: true,
            cache_as_bitmap: false,
        }
    }
}

/// The fields a PlaceObject sets (Modify or Replace).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlaceDelta {
    /// Replace: the new character.
    pub character: Option<CharacterId>,
    pub matrix: Option<Matrix>,
    pub cxform: Option<ColorTransform>,
    pub ratio: Option<u16>,
    pub name: Option<Rc<str>>,
    pub clip_depth: Option<u16>,
    pub filters: Option<Rc<[Filter]>>,
    pub blend: Option<BlendMode>,
    pub visible: Option<bool>,
    pub cache_as_bitmap: Option<bool>,
}

impl PlaceDelta {
    fn from_place(p: &PlaceObject, version: u8, base: CharacterId) -> PlaceDelta {
        PlaceDelta {
            character: match p.action {
                PlaceAction::Place(id) | PlaceAction::Replace(id) => Some(base | id as CharacterId),
                PlaceAction::Modify => None,
            },
            matrix: p.matrix.as_ref().map(Matrix::from_swf),
            cxform: p.color_transform.as_ref().map(ColorTransform::from_swf),
            ratio: p.ratio,
            name: p.name.map(|n| Rc::from(n.decode(version).as_ref())),
            clip_depth: p.clip_depth,
            filters: p.filters.as_ref().map(|f| Rc::from(f.as_slice())),
            blend: p.blend_mode,
            visible: p.visible,
            cache_as_bitmap: p.cache_as_bitmap,
        }
    }

    pub fn apply(&self, s: &mut PlaceState) {
        if let Some(v) = self.matrix {
            s.matrix = v;
        }
        if let Some(v) = self.cxform {
            s.cxform = v;
        }
        if let Some(v) = self.ratio {
            s.ratio = v;
        }
        if let Some(v) = &self.name {
            s.name = Some(v.clone());
        }
        if let Some(v) = self.clip_depth {
            s.clip_depth = Some(v);
        }
        if let Some(v) = &self.filters {
            s.filters = v.clone();
        }
        if let Some(v) = self.blend {
            s.blend = v;
        }
        if let Some(v) = self.visible {
            s.visible = v;
        }
        if let Some(v) = self.cache_as_bitmap {
            s.cache_as_bitmap = v;
        }
    }

    /// Folds a later delta into this one.
    fn merge(&mut self, o: PlaceDelta) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f; } )* };
        }
        take!(character, matrix, cxform, ratio, name, clip_depth, filters, blend, visible, cache_as_bitmap);
    }
}

/// One CLIPACTIONRECORD of a placement (AVM1 onClipEvent), for plan 3.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipActionRef {
    pub events: u32,
    pub key_code: Option<u8>,
    pub actions: ActionRef,
}

/// One placed instance at one depth, frames `start..end`.
#[derive(Debug, Clone)]
pub struct Span {
    pub start: u16,
    /// Exclusive; `OPEN` until removed.
    pub end: u16,
    pub character: CharacterId,
    pub place: PlaceState,
    /// Later changes, in frame order (never at `start`, which is folded into
    /// `place`). Each holds everything changed since `start`, so a frame
    /// needs only the last one before it.
    pub keyframes: Vec<(u16, PlaceDelta)>,
    pub clip_actions: Rc<[ClipActionRef]>,
    /// PlaceObject3's class name (AS3), for plan 4.
    pub class_name: Option<Rc<str>>,
}

/// An instance resolved at a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    /// The frame its span starts: with the depth, it names the instance.
    pub start: u16,
    pub character: CharacterId,
    pub state: PlaceState,
    pub clip_actions: Rc<[ClipActionRef]>,
}

impl Span {
    pub fn covers(&self, frame: u16) -> bool {
        self.start <= frame && frame < self.end
    }

    pub fn resolve(&self, frame: u16) -> Placement {
        let mut state = self.place.clone();
        let mut character = self.character;
        let i = self.keyframes.partition_point(|(f, _)| *f <= frame);
        if let Some((_, d)) = i.checked_sub(1).and_then(|i| self.keyframes.get(i)) {
            d.apply(&mut state);
            if let Some(c) = d.character {
                character = c;
            }
        }
        Placement { start: self.start, character, state, clip_actions: self.clip_actions.clone() }
    }
}

/// A sprite's (or the root's) frames. Built once from the frame tags; the
/// root's grows while the file streams in.
#[derive(Debug, Default, Clone)]
pub struct Timeline {
    depths: BTreeMap<Depth, Vec<Span>>,
    /// `changes[f]`: depths where a span starts, ends or changes at frame
    /// `f` (index 0 unused).
    changes: Vec<Vec<Depth>>,
    /// Frames whose ShowFrame has been read.
    loaded: u16,
}

impl Timeline {
    pub fn new() -> Timeline {
        Timeline { depths: BTreeMap::new(), changes: vec![Vec::new(), Vec::new()], loaded: 0 }
    }

    pub fn frames_loaded(&self) -> u16 {
        self.loaded
    }

    /// The frame the next tags belong to.
    pub fn building_frame(&self) -> u16 {
        self.loaded.saturating_add(1)
    }

    fn note(&mut self, frame: u16, depth: Depth) {
        let f = frame as usize;
        while self.changes.len() <= f {
            self.changes.push(Vec::new());
        }
        if !self.changes[f].contains(&depth) {
            self.changes[f].push(depth);
        }
    }

    fn open_span(&mut self, depth: Depth) -> Option<&mut Span> {
        self.depths.get_mut(&depth)?.last_mut().filter(|s| s.end == OPEN)
    }

    /// Ends the open span at `depth` before `frame`; drops it if that leaves
    /// it empty (placed and removed in one frame).
    fn close(&mut self, depth: Depth, frame: u16) {
        if let Some(spans) = self.depths.get_mut(&depth) {
            if let Some(s) = spans.last_mut().filter(|s| s.end == OPEN) {
                s.end = frame;
                if s.start >= frame {
                    spans.pop();
                }
            }
        }
    }

    pub fn place(&mut self, p: &PlaceObject, version: u8, library: &mut Library) {
        let frame = self.building_frame();
        let depth = p.depth;
        let delta = PlaceDelta::from_place(p, version, library.base);
        let new_char = match p.action {
            PlaceAction::Place(id) => Some(id),
            PlaceAction::Replace(id) if self.open_span(depth).is_none() => Some(id),
            _ => None,
        };
        if let Some(id) = new_char {
            self.close(depth, frame);
            let mut place = PlaceState::default();
            delta.apply(&mut place);
            let clip_actions: Vec<ClipActionRef> = p
                .clip_actions
                .iter()
                .flatten()
                .map(|a| ClipActionRef { events: a.events, key_code: a.key_code, actions: library.add_actions(a.actions) })
                .collect();
            let span = Span {
                start: frame,
                end: OPEN,
                character: library.base | id as CharacterId,
                place,
                keyframes: Vec::new(),
                clip_actions: clip_actions.into(),
                class_name: p.class_name.map(|n| Rc::from(n.decode(version).as_ref())),
            };
            self.depths.entry(depth).or_default().push(span);
            self.note(frame, depth);
            return;
        }
        let Some(span) = self.open_span(depth) else {
            return;
        };
        if span.start == frame {
            delta.apply(&mut span.place);
            if let Some(c) = delta.character {
                span.character = c;
            }
        } else if let Some((f, d)) = span.keyframes.last_mut().filter(|(f, _)| *f == frame) {
            let _ = f;
            d.merge(delta);
        } else {
            let mut all = span.keyframes.last().map(|(_, d)| d.clone()).unwrap_or_default();
            all.merge(delta);
            span.keyframes.push((frame, all));
        }
        self.note(frame, depth);
    }

    pub fn remove(&mut self, depth: Depth) {
        let frame = self.building_frame();
        if self.open_span(depth).is_some() {
            self.close(depth, frame);
            self.note(frame, depth);
        }
    }

    pub fn show_frame(&mut self) {
        self.loaded = self.loaded.saturating_add(1);
        let f = self.loaded as usize + 1;
        while self.changes.len() <= f {
            self.changes.push(Vec::new());
        }
    }

    /// The sprite is fully read: gives back the room left for more.
    pub fn finish(&mut self) {
        for spans in self.depths.values_mut() {
            for s in spans.iter_mut() {
                s.keyframes.shrink_to_fit();
            }
            spans.shrink_to_fit();
        }
        for c in &mut self.changes {
            c.shrink_to_fit();
        }
        self.changes.shrink_to_fit();
    }

    /// The display list frame `frame` should have, in depth order.
    pub fn state_at(&self, frame: u16) -> impl Iterator<Item = (Depth, Placement)> + '_ {
        self.depths.iter().filter_map(move |(d, spans)| Some((*d, span_at(spans, frame)?.resolve(frame))))
    }

    /// The instance at one depth at `frame`.
    pub fn placement_at(&self, depth: Depth, frame: u16) -> Option<Placement> {
        Some(span_at(self.depths.get(&depth)?, frame)?.resolve(frame))
    }

    pub fn span_at(&self, depth: Depth, frame: u16) -> Option<&Span> {
        span_at(self.depths.get(&depth)?, frame)
    }

    /// Depths whose instance starts, ends or changes at `frame`.
    pub fn changes_at(&self, frame: u16) -> &[Depth] {
        self.changes.get(frame as usize).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Every span, for tools.
    pub fn spans(&self) -> impl Iterator<Item = (Depth, &Span)> + '_ {
        self.depths.iter().flat_map(|(d, v)| v.iter().map(move |s| (*d, s)))
    }
}

fn span_at(spans: &[Span], frame: u16) -> Option<&Span> {
    let i = spans.partition_point(|s| s.start <= frame);
    let s = spans.get(i.checked_sub(1)?)?;
    s.covers(frame).then_some(s)
}

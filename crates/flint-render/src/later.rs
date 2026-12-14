//! BitmapData.draw puts off its rendering until something needs the pixels.
//! Games paint whole sets of pictures at once when a level starts, most of
//! them for screens shown later; done on the spot that is a long freeze.
//! What is never asked for is painted in the spare time after a frame.
//! Copies and fills between bitmaps that are waiting wait with them.

use flint_core::fast::IntSet;
use flint_core::Quality;
use flint_core::render::{BitmapHandle, BitmapOp, ColorTransform, Command, CommandList, Matrix, ShapeHandle};
use flint_swf::BlendMode;

use super::{GlBackend, Paint};

/// Commands waiting, at most. Beyond it the oldest draws run at once.
const MAX_WAITING: usize = 50_000;
/// Pixels of disposed bitmaps kept for waiting edits (4 bytes each).
const MAX_KEPT_PIXELS: usize = 8 << 20;

enum Op {
    Fill([u8; 4]),
    Blit { source: BitmapHandle, transform: Matrix, color: ColorTransform, smooth: bool, blend: Option<BlendMode> },
    Draw(CommandList),
}

impl Op {
    fn of(op: &BitmapOp<'_>) -> Option<Op> {
        Some(match *op {
            BitmapOp::Fill(c) => Op::Fill(c),
            BitmapOp::Blit { source, transform, color, smooth, blend } => Op::Blit { source, transform, color, smooth, blend },
            BitmapOp::Draw(list) => Op::Draw(list.clone()),
            BitmapOp::Filter { .. } => return None,
        })
    }

    fn get(&self) -> BitmapOp<'_> {
        match *self {
            Op::Fill(c) => BitmapOp::Fill(c),
            Op::Blit { source, transform, color, smooth, blend } => BitmapOp::Blit { source, transform, color, smooth, blend },
            Op::Draw(ref list) => BitmapOp::Draw(list),
        }
    }

    fn size(&self) -> usize {
        match self {
            Op::Draw(list) => list.commands.len() + 1,
            _ => 1,
        }
    }
}

pub(super) struct Waiting {
    dest: BitmapHandle,
    clip: [i32; 4],
    op: Op,
    /// The stage's quality when the script drew.
    quality: Quality,
    /// Bitmaps it shows, and the shapes it must still find.
    reads: IntSet<u32>,
    shapes: IntSet<u32>,
}

#[derive(Default)]
pub(super) struct Later {
    /// In the order the script drew.
    queue: Vec<Waiting>,
    commands: usize,
    /// Disposed bitmaps that waiting edits still show, and their size.
    kept: Vec<BitmapHandle>,
    kept_pixels: usize,
}

/// What is about to happen, and so what must be painted first.
#[derive(Default)]
pub(super) struct Need {
    pub reads: IntSet<u32>,
    pub writes: IntSet<u32>,
    pub shape: Option<u32>,
}

impl Need {
    pub fn read(b: BitmapHandle) -> Need {
        Need { reads: IntSet::from_iter([b.0]), ..Need::default() }
    }

    pub fn write(b: BitmapHandle) -> Need {
        Need { writes: IntSet::from_iter([b.0]), ..Need::default() }
    }

    pub fn shape(s: ShapeHandle) -> Need {
        Need { shape: Some(s.0), ..Need::default() }
    }
}

impl GlBackend {
    /// Bitmaps and shapes a list uses.
    fn uses(&self, list: &CommandList) -> (IntSet<u32>, IntSet<u32>) {
        let (mut reads, mut shapes) = (IntSet::default(), IntSet::default());
        for c in &list.commands {
            match c {
                Command::DrawBitmap { bitmap, .. } => {
                    reads.insert(bitmap.0);
                }
                Command::DrawShape { shape, .. } if shapes.insert(shape.0) => {
                    let Some(Some(e)) = self.shapes.get(shape.0 as usize) else {
                        continue;
                    };
                    for p in e.src.fills.iter().chain(&e.src.line_paints).flatten() {
                        if let Paint::Bitmap { handle, .. } = p {
                            reads.insert(handle.0);
                        }
                    }
                }
                _ => {}
            }
        }
        (reads, shapes)
    }

    fn paintable(&self, b: BitmapHandle) -> bool {
        let fits = |n: u32| n > 0 && n <= self.max_texture;
        matches!(self.bitmaps.get(b.0 as usize), Some(Some(t)) if fits(t.w) && fits(t.h))
    }

    /// Takes an edit of `dest` to do later. False when it has to be now:
    /// what could fail is tried on the spot, for the caller to fall back.
    pub(super) fn put_off(&mut self, dest: BitmapHandle, clip: [i32; 4], op: &BitmapOp<'_>) -> bool {
        if !self.paintable(dest) {
            return false;
        }
        let (reads, shapes) = match op {
            BitmapOp::Draw(list) => {
                let fits = |n: u32| n > 0 && n <= self.max_texture;
                // Cached layers are shared with the stage, whose state moves on.
                let cached = |c: &Command| matches!(c, Command::PushLayer { cache_key: Some(_), .. } | Command::DropCache(_));
                if !fits(list.viewport.width_px) || !fits(list.viewport.height_px) || list.commands.iter().any(cached) {
                    return false;
                }
                self.uses(list)
            }
            // Quick to do, unless it would have to wait for a draw.
            BitmapOp::Fill(_) if self.waits(dest, None) => Default::default(),
            BitmapOp::Blit { source, blend, .. }
                if self.waits(dest, Some(*source))
                    && self.paintable(*source)
                    && blend.and_then(super::blend::shader_mode).is_none() =>
            {
                (IntSet::from_iter([source.0]), IntSet::default())
            }
            _ => return false,
        };
        let Some(op) = Op::of(op) else {
            return false;
        };
        self.later.commands += op.size();
        self.later.queue.push(Waiting { dest, clip, op, quality: self.quality, reads, shapes });
        while self.later.commands > MAX_WAITING {
            let half = self.later.queue.len().div_ceil(2);
            self.paint_first(half);
        }
        true
    }

    /// A waiting edit comes before one of `dest` that shows `source`.
    fn waits(&self, dest: BitmapHandle, source: Option<BitmapHandle>) -> bool {
        self.later.queue.iter().any(|w| w.dest == dest || Some(w.dest) == source || w.reads.contains(&dest.0))
    }

    fn paint(&mut self, w: Waiting) {
        self.later.commands -= w.op.size();
        let quality = std::mem::replace(&mut self.quality, w.quality);
        let _ = self.bitmap_op(w.dest, w.clip, w.op.get());
        self.quality = quality;
    }

    /// Paints the waiting draws that what comes next depends on, or that
    /// depend on what it is about to change, in their order.
    pub(super) fn settle(&mut self, mut need: Need) {
        if self.later.queue.is_empty() {
            return;
        }
        let mut now = Vec::new();
        for (i, w) in self.later.queue.iter().enumerate().rev() {
            let d = w.dest.0;
            if need.reads.contains(&d)
                || need.writes.contains(&d)
                || need.shape.is_some_and(|s| w.shapes.contains(&s))
                || !w.reads.is_disjoint(&need.writes)
            {
                need.writes.insert(d);
                need.reads.extend(&w.reads);
                now.push(i);
            }
        }
        if now.is_empty() {
            return;
        }
        let mut now = now.into_iter().rev().peekable();
        let (mut run, mut keep) = (Vec::new(), Vec::new());
        for (i, w) in std::mem::take(&mut self.later.queue).into_iter().enumerate() {
            if now.next_if_eq(&i).is_some() {
                run.push(w);
            } else {
                keep.push(w);
            }
        }
        self.later.queue = keep;
        for w in run {
            self.paint(w);
        }
        self.free_kept();
    }

    /// Paints what a list shows.
    pub(super) fn settle_list(&mut self, list: &CommandList) {
        if !self.later.queue.is_empty() {
            let (reads, _) = self.uses(list);
            self.settle(Need { reads, ..Need::default() });
        }
    }

    /// The bitmap is going: what waits to be put on it no longer matters,
    /// unless another edit still shows it. Then the texture goes after that
    /// edit, and this says false.
    pub(super) fn forget(&mut self, b: BitmapHandle) -> bool {
        if self.later.queue.iter().any(|w| w.reads.contains(&b.0)) {
            if let Some(Some(t)) = self.bitmaps.get(b.0 as usize) {
                self.later.kept_pixels += t.w as usize * t.h as usize;
                self.later.kept.push(b);
            }
            while self.later.kept_pixels > MAX_KEPT_PIXELS {
                let half = self.later.queue.len().div_ceil(2);
                self.paint_first(half);
            }
            return false;
        }
        let commands = &mut self.later.commands;
        self.later.queue.retain(|w| {
            let keep = w.dest != b;
            if !keep {
                *commands -= w.op.size();
            }
            keep
        });
        true
    }

    /// Frees the textures kept for edits that have now been painted.
    fn free_kept(&mut self) {
        if self.later.kept.is_empty() {
            return;
        }
        let mut used: IntSet<u32> = IntSet::default();
        for w in &self.later.queue {
            used.extend(&w.reads);
        }
        for b in std::mem::take(&mut self.later.kept) {
            if used.contains(&b.0) {
                self.later.kept.push(b);
            } else {
                if let Some(Some(t)) = self.bitmaps.get(b.0 as usize) {
                    self.later.kept_pixels -= t.w as usize * t.h as usize;
                }
                self.delete_bitmap(b);
            }
        }
    }

    fn paint_first(&mut self, n: usize) {
        let rest = self.later.queue.split_off(n);
        for w in std::mem::replace(&mut self.later.queue, rest) {
            self.paint(w);
        }
        self.free_kept();
    }

    /// Paints from the oldest on for as long as `more` says.
    pub(super) fn paint_waiting(&mut self, more: &mut dyn FnMut() -> bool) {
        if self.later.queue.is_empty() {
            return;
        }
        let mut queue = std::mem::take(&mut self.later.queue).into_iter();
        while more() {
            let Some(w) = queue.next() else {
                break;
            };
            self.paint(w);
        }
        self.later.queue = queue.collect();
        self.free_kept();
    }
}

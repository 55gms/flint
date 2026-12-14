//! A shape's paths, packed. A movie can hold a million edges, nearly all of
//! them never drawn in a session, so they are kept as variable-length
//! differences (about as small as in the file) and unpacked to be read.

use crate::library::{PathEdge, ShapePath};
use flint_swf::ShapeRecord;

/// Paths in drawing order. `reader` gives them back exactly.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackedPaths(Box<[u8]>);

#[derive(Debug, Default)]
pub struct PathPacker {
    out: Vec<u8>,
    /// Where the last edge ended: paths mostly continue from there.
    pos: (i32, i32),
}

fn zigzag(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

fn unzigzag(v: u32) -> i32 {
    (v >> 1) as i32 ^ -((v & 1) as i32)
}

impl PathPacker {
    fn uint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.out.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.out.push(v as u8);
    }

    fn delta(&mut self, from: i32, to: i32) {
        self.uint(zigzag(to.wrapping_sub(from)) as u64);
    }

    pub fn push(&mut self, p: &ShapePath) {
        self.uint(p.fill0 as u64);
        self.uint(p.fill1 as u64);
        self.uint(p.line as u64);
        self.uint(p.edges.len() as u64);
        self.delta(self.pos.0, p.start.0);
        self.delta(self.pos.1, p.start.1);
        let mut at = p.start;
        for e in &p.edges {
            // The low bit of the first number tells curves from lines.
            match *e {
                PathEdge::Line { x, y } => {
                    self.uint((zigzag(x.wrapping_sub(at.0)) as u64) << 1);
                    self.delta(at.1, y);
                }
                PathEdge::Curve { cx, cy, x, y } => {
                    self.uint((zigzag(cx.wrapping_sub(at.0)) as u64) << 1 | 1);
                    self.delta(at.1, cy);
                    self.delta(cx, x);
                    self.delta(cy, y);
                }
            }
            at = e.end();
        }
        self.pos = at;
    }

    pub fn finish(self) -> PackedPaths {
        PackedPaths(self.out.into())
    }
}

impl PackedPaths {
    pub fn pack(paths: &[ShapePath]) -> PackedPaths {
        let mut p = PathPacker::default();
        paths.iter().for_each(|path| p.push(path));
        p.finish()
    }

    pub fn reader(&self) -> PathReader<'_> {
        PathReader::over(&self.0)
    }

    pub fn unpack(&self) -> Vec<ShapePath> {
        let mut r = self.reader();
        let mut out = Vec::new();
        while let Some(p) = r.next() {
            out.push(p.clone());
        }
        out
    }
}

/// Unpacks one path at a time into the same space.
pub struct PathReader<'a> {
    data: &'a [u8],
    pos: (i32, i32),
    path: ShapePath,
}

impl<'a> PathReader<'a> {
    fn over(data: &'a [u8]) -> Self {
        let path = ShapePath { fill0: 0, fill1: 0, line: 0, start: (0, 0), edges: Vec::new() };
        PathReader { data, pos: (0, 0), path }
    }

    fn uint(&mut self) -> u64 {
        let (mut v, mut shift) = (0u64, 0);
        while let Some((b, rest)) = self.data.split_first() {
            self.data = rest;
            v |= ((b & 0x7f) as u64) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                break;
            }
        }
        v
    }

    fn delta(&mut self, from: i32) -> i32 {
        from.wrapping_add(unzigzag(self.uint() as u32))
    }

    /// The next path, valid until the one after it is asked for.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<&ShapePath> {
        if self.data.is_empty() {
            return None;
        }
        self.path.fill0 = self.uint() as u32;
        self.path.fill1 = self.uint() as u32;
        self.path.line = self.uint() as u32;
        let n = self.uint() as usize;
        let mut at = (self.delta(self.pos.0), self.delta(self.pos.1));
        self.path.start = at;
        self.path.edges.clear();
        self.path.edges.reserve(n);
        for _ in 0..n {
            let first = self.uint();
            let x = at.0.wrapping_add(unzigzag((first >> 1) as u32));
            let y = self.delta(at.1);
            let e = if first & 1 == 0 {
                PathEdge::Line { x, y }
            } else {
                PathEdge::Curve { cx: x, cy: y, x: self.delta(x), y: self.delta(y) }
            };
            at = e.end();
            self.path.edges.push(e);
        }
        self.pos = at;
        Some(&self.path)
    }
}

/// A morph's shape records, packed the same way. New styles are left out:
/// a morph's styles come with its definition.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackedRecords {
    data: Box<[u8]>,
    count: u32,
}

impl PackedRecords {
    pub fn pack(records: &[ShapeRecord]) -> PackedRecords {
        let mut p = PathPacker::default();
        for r in records {
            match *r {
                ShapeRecord::StraightEdge { dx, dy } => {
                    p.uint((zigzag(dx) as u64) << 2);
                    p.delta(0, dy);
                }
                ShapeRecord::CurvedEdge { cx, cy, ax, ay } => {
                    p.uint((zigzag(cx) as u64) << 2 | 1);
                    for v in [cy, ax, ay] {
                        p.delta(0, v);
                    }
                }
                ShapeRecord::StyleChange { move_to, fill0, fill1, line, .. } => {
                    let has = move_to.is_some() as u64
                        | (fill0.is_some() as u64) << 1
                        | (fill1.is_some() as u64) << 2
                        | (line.is_some() as u64) << 3;
                    p.uint(has << 2 | 2);
                    if let Some((x, y)) = move_to {
                        p.delta(0, x);
                        p.delta(0, y);
                    }
                    for v in [fill0, fill1, line].into_iter().flatten() {
                        p.uint(v as u64);
                    }
                }
            }
        }
        PackedRecords { data: p.out.into(), count: records.len() as u32 }
    }

    pub fn unpack(&self) -> Vec<ShapeRecord> {
        let mut r = PathReader::over(&self.data);
        (0..self.count)
            .map(|_| {
                let first = r.uint();
                let v = first >> 2;
                match first & 3 {
                    0 => ShapeRecord::StraightEdge { dx: unzigzag(v as u32), dy: r.delta(0) },
                    1 => ShapeRecord::CurvedEdge {
                        cx: unzigzag(v as u32),
                        cy: r.delta(0),
                        ax: r.delta(0),
                        ay: r.delta(0),
                    },
                    _ => ShapeRecord::StyleChange {
                        move_to: (v & 1 != 0).then(|| (r.delta(0), r.delta(0))),
                        fill0: (v & 2 != 0).then(|| r.uint() as u32),
                        fill1: (v & 4 != 0).then(|| r.uint() as u32),
                        line: (v & 8 != 0).then(|| r.uint() as u32),
                        new_styles: None,
                    },
                }
            })
            .collect()
    }
}

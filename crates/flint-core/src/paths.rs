//! A shape's paths, packed. A movie can hold a million edges, nearly all of
//! them never drawn in a session, so they are kept as variable-length
//! differences (about as small as in the file) and unpacked to be read.

use crate::library::{PathEdge, ShapePath};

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
        PathReader {
            data: &self.0,
            pos: (0, 0),
            path: ShapePath { fill0: 0, fill1: 0, line: 0, start: (0, 0), edges: Vec::new() },
        }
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

impl PathReader<'_> {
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

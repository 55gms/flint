//! Hit testing on the original curves: a point is inside a fill when it
//! crosses that fill's edges an odd number of times (fill0 and fill1 sides
//! counted, so shared edges cancel), or within half a stroke's width of a
//! stroke. Bounds are checked first.

use crate::display::{DisplayTree, NodeId, NodeKind};
use crate::geom::Matrix;
use crate::library::{Character, CharacterId, Library, PathEdge, ShapeDef};

/// Segments of a path with curves flattened (twips).
fn flatten(start: (i32, i32), edges: &[PathEdge], out: &mut Vec<((f32, f32), (f32, f32))>) {
    let mut p = (start.0 as f32, start.1 as f32);
    for e in edges {
        match *e {
            PathEdge::Line { x, y } => {
                let q = (x as f32, y as f32);
                out.push((p, q));
                p = q;
            }
            PathEdge::Curve { cx, cy, x, y } => {
                let c = (cx as f32, cy as f32);
                let q = (x as f32, y as f32);
                let len = (c.0 - p.0).abs() + (c.1 - p.1).abs() + (q.0 - c.0).abs() + (q.1 - c.1).abs();
                let n = ((len / 40.0) as usize).clamp(2, 16);
                let mut prev = p;
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let u = 1.0 - t;
                    let pt = (u * u * p.0 + 2.0 * u * t * c.0 + t * t * q.0, u * u * p.1 + 2.0 * u * t * c.1 + t * t * q.1);
                    out.push((prev, pt));
                    prev = pt;
                }
                p = q;
            }
        }
    }
}

fn crosses(seg: &((f32, f32), (f32, f32)), x: f32, y: f32) -> bool {
    let ((x0, y0), (x1, y1)) = *seg;
    if (y0 > y) == (y1 > y) {
        return false;
    }
    let t = (y - y0) / (y1 - y0);
    x0 + t * (x1 - x0) > x
}

fn dist2(seg: &((f32, f32), (f32, f32)), x: f32, y: f32) -> f32 {
    let ((x0, y0), (x1, y1)) = *seg;
    let (dx, dy) = (x1 - x0, y1 - y0);
    let l = dx * dx + dy * dy;
    let t = if l > 0.0 { (((x - x0) * dx + (y - y0) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
    let (px, py) = (x0 + t * dx - x, y0 + t * dy - y);
    px * px + py * py
}

/// Is (x, y), in the shape's twips, on the shape?
pub fn shape_hit(s: &ShapeDef, x: f32, y: f32) -> bool {
    let b = &s.bounds;
    if b.is_empty() || x < b.x0 || x > b.x1 || y < b.y0 || y > b.y1 {
        return false;
    }
    let mut segs = Vec::new();
    // Fills: odd crossings per style.
    let mut counts: Vec<u32> = vec![0; s.fills.len() + 1];
    let mut paths = s.paths.reader();
    while let Some(p) = paths.next() {
        if p.fill0 == 0 && p.fill1 == 0 {
            continue;
        }
        segs.clear();
        flatten(p.start, &p.edges, &mut segs);
        let n = segs.iter().filter(|g| crosses(g, x, y)).count() as u32;
        if n == 0 {
            continue;
        }
        if (p.fill0 as usize) < counts.len() && p.fill0 != 0 {
            counts[p.fill0 as usize] += n;
        }
        if (p.fill1 as usize) < counts.len() && p.fill1 != 0 {
            counts[p.fill1 as usize] += n;
        }
    }
    if counts.iter().any(|c| c % 2 == 1) {
        return true;
    }
    // Strokes.
    if s.lines.is_empty() {
        return false;
    }
    let mut paths = s.paths.reader();
    while let Some(p) = paths.next() {
        let Some(l) = (p.line as usize).checked_sub(1).and_then(|i| s.lines.get(i)) else {
            continue;
        };
        let half = (l.width as f32).max(20.0) / 2.0;
        segs.clear();
        flatten(p.start, &p.edges, &mut segs);
        if segs.iter().any(|g| dist2(g, x, y) <= half * half) {
            return true;
        }
    }
    false
}

/// Is (x, y), in the character's own twips, on library character `id`
/// (sprites at their first frame, buttons by their hit area)?
pub fn character_hit(lib: &Library, id: CharacterId, ratio: u16, x: f32, y: f32, depth: u32) -> bool {
    if depth > 32 {
        return false;
    }
    match lib.get(id) {
        Some(Character::Shape(s)) => shape_hit(s, x, y),
        Some(Character::Morph(m)) => {
            let (s, _) = crate::morph::morph_at(m, ratio);
            shape_hit(&s, x, y)
        }
        Some(Character::Text(t)) => contains(&t.bounds, x, y),
        Some(Character::EditText(t)) => contains(&t.bounds, x, y),
        Some(Character::Bitmap(b)) => x >= 0.0 && y >= 0.0 && x < b.width.get() as f32 * 20.0 && y < b.height.get() as f32 * 20.0,
        Some(Character::Sprite(s)) => s.timeline.state_at(1).any(|(_, p)| {
            if p.state.clip_depth.is_some() {
                return false;
            }
            match p.state.matrix.invert() {
                Some(inv) => {
                    let (lx, ly) = inv.apply(x, y);
                    character_hit(lib, p.character, p.state.ratio, lx, ly, depth + 1)
                }
                None => false,
            }
        }),
        Some(Character::Button(b)) => button_area_hit(lib, b, x, y, depth + 1),
        _ => false,
    }
}

/// A button's hit-state records.
pub fn button_area_hit(lib: &Library, b: &crate::library::ButtonDef, x: f32, y: f32, depth: u32) -> bool {
    b.records.iter().filter(|r| r.states & flint_swf::tags::button::BUTTON_STATE_HIT_TEST != 0).any(|r| {
        match Matrix::from_swf(&r.matrix).invert() {
            Some(inv) => {
                let (lx, ly) = inv.apply(x, y);
                character_hit(lib, crate::library::sibling(b.id, r.id), 0, lx, ly, depth)
            }
            None => false,
        }
    })
}

fn contains(b: &crate::geom::Bounds, x: f32, y: f32) -> bool {
    !b.is_empty() && x >= b.x0 && x <= b.x1 && y >= b.y0 && y <= b.y1
}

/// Is the point (in `id`'s parent coordinates, twips) on the node's
/// content? `shape` false tests bounds only. Masks are honoured for
/// children; invisible children are skipped only when `visible_only`.
pub fn node_hit(tree: &DisplayTree, lib: &Library, id: NodeId, x: f32, y: f32, shape: bool, visible_only: bool) -> bool {
    let Some(n) = tree.get(id) else {
        return false;
    };
    if visible_only && !n.visible {
        return false;
    }
    let Some(inv) = n.inner_matrix().invert() else {
        return false;
    };
    let (lx, ly) = inv.apply(x, y);
    if n.scroll.is_some_and(|r| !contains(&r, lx, ly)) {
        return false;
    }
    if !shape {
        let b = crate::bounds::subtree_bounds(tree, lib, id, &Matrix::IDENTITY);
        return contains(&b, lx, ly);
    }
    local_hit(tree, lib, id, lx, ly, visible_only)
}

/// The same test with the point already in the node's own coordinates.
pub fn local_hit(tree: &DisplayTree, lib: &Library, id: NodeId, x: f32, y: f32, visible_only: bool) -> bool {
    let Some(n) = tree.get(id) else {
        return false;
    };
    match n.kind {
        NodeKind::Clip(_) => {
            if let Some(d) = &n.script.drawing {
                if shape_hit(&d.current(), x, y) {
                    return true;
                }
            }
            children_hit(tree, lib, id, x, y, visible_only)
        }
        NodeKind::Button(b) => match lib.get(b) {
            Some(Character::Button(def)) => button_area_hit(lib, def, x, y, 0),
            _ => false,
        },
        NodeKind::EditText(_) if n.text.is_some() => contains(&n.text.as_ref().unwrap().bounds, x, y),
        kind => character_hit(lib, kind.character(), n.ratio, x, y, 0),
    }
}

fn children_hit(tree: &DisplayTree, lib: &Library, id: NodeId, x: f32, y: f32, visible_only: bool) -> bool {
    let Some(n) = tree.get(id) else {
        return false;
    };
    let kids: Vec<(NodeId, Option<i32>, i32)> =
        n.kids().filter_map(|c| tree.get(c).map(|cn| (c, cn.clip_depth, cn.depth))).collect();
    // Masks: a child under a mask hits only where the mask does.
    let mut masks: Vec<(i32, bool)> = Vec::new();
    for (c, clip, depth) in kids {
        while let Some(&(cd, _)) = masks.last() {
            if depth > cd {
                masks.pop();
            } else {
                break;
            }
        }
        if let Some(cd) = clip {
            let hit = node_hit(tree, lib, c, x, y, true, false);
            masks.push((cd, hit));
            continue;
        }
        if masks.iter().any(|(_, h)| !h) {
            continue;
        }
        if tree.get(c).is_some_and(|cn| cn.script.is_mask) {
            continue;
        }
        if node_hit(tree, lib, c, x, y, true, visible_only) {
            return true;
        }
    }
    false
}

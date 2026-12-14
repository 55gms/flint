//! Bounds of characters and display subtrees.

use crate::display::{DisplayTree, Node, NodeId, NodeKind};
use crate::geom::{Bounds, Matrix};
use crate::library::{Character, CharacterId, Library};

/// A character's own bounds in its twips, stroked (`edges` false) or
/// without stroke widths (`edges` true). Morphs use `ratio`.
pub fn character_bounds(library: &Library, id: CharacterId, ratio: u16, edges: bool) -> Bounds {
    match library.get(id) {
        Some(Character::Shape(s)) => {
            if edges {
                s.edge_bounds
            } else {
                s.bounds
            }
        }
        Some(Character::Morph(m)) => {
            let t = ratio as f32 / 65535.0;
            let (a, b) = if edges { (m.start_edge_bounds, m.end_edge_bounds) } else { (m.start_bounds, m.end_bounds) };
            let l = |x: f32, y: f32| x + (y - x) * t;
            Bounds::new(l(a.x0, b.x0), l(a.y0, b.y0), l(a.x1, b.x1), l(a.y1, b.y1))
        }
        Some(Character::Text(t)) => t.bounds,
        Some(Character::EditText(t)) => t.bounds,
        Some(Character::Bitmap(b)) => Bounds::new(0.0, 0.0, b.width.get() as f32 * 20.0, b.height.get() as f32 * 20.0),
        _ => Bounds::EMPTY,
    }
}

/// The bounds of `id` and everything under it, with `m` applied to the
/// node's own coordinates (its matrix is not included).
pub fn subtree_bounds(tree: &DisplayTree, library: &Library, id: NodeId, m: &Matrix) -> Bounds {
    drawn_bounds(tree, library, id, m, &|_| (0.0, 0.0))
}

/// `subtree_bounds` with each node under `id` grown by `pad`: how far its
/// filters draw past it, in `m`'s target units.
pub fn drawn_bounds(tree: &DisplayTree, library: &Library, id: NodeId, m: &Matrix, pad: &dyn Fn(&Node) -> (f32, f32)) -> Bounds {
    let Some(n) = tree.get(id) else {
        return Bounds::EMPTY;
    };
    if let Some(r) = n.scroll {
        return r.transform(m);
    }
    match n.kind {
        NodeKind::Clip(_) | NodeKind::Button(_) => {
            let mut b = match &n.script.drawing {
                Some(d) if !d.is_empty() => d.current().bounds.transform(m),
                _ => Bounds::EMPTY,
            };
            for c in n.kids() {
                if let Some(cn) = tree.get(c) {
                    if (!cn.visible || cn.clip_depth.is_some()) && n.list.is_none() {
                        continue;
                    }
                    let cb = drawn_bounds(tree, library, c, &m.mul(&cn.inner_matrix()), pad);
                    let (px, py) = pad(cn);
                    b = b.union(&cb.grow(px, py));
                }
            }
            b
        }
        NodeKind::EditText(_) if n.text.is_some() => n.text.as_ref().unwrap().bounds.transform(m),
        kind => character_bounds(library, kind.character(), n.ratio, false).transform(m),
    }
}

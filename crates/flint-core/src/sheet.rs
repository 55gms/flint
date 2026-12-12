//! Library contact sheets: every shape, morph (at three ratios), bitmap and
//! static text of a movie laid out on pages of cells, each drawn at x0.25,
//! x1 and x8 of the size that fits its cell, clipped to the cell. No
//! timeline and no scripts run, so a sheet checks rendering alone.
//!
//! Flint draws a page with `Player::render_sheet`; `flint-census sheet`
//! writes the same page as a SWF for Ruffle, so both use this layout.

use flint_swf::FillStyle;

use crate::bounds::character_bounds;
use crate::geom::{Bounds, ColorTransform, Matrix};
use crate::library::{Character, CharacterId, Library, sibling};
use crate::render::{Command, Viewport};
use crate::{Player, ShapeKey};

/// Page size in pixels; the SWF stage of a sheet page is this size too.
pub const PAGE_W: u32 = 2048;
pub const PAGE_H: u32 = 2048;
/// The square a character is drawn and clipped in.
pub const CELL: u32 = 64;
/// Space between cells, and the label strip under each row.
pub const GAP: u32 = 4;
pub const LABEL: u32 = 12;
/// The scales of the three cells of an item, against the fitting size.
pub const SCALES: [f32; 3] = [0.25, 1.0, 8.0];
/// Morph ratios shown.
pub const RATIOS: [u16; 3] = [0, 32768, 65535];
/// The fitted size leaves this fraction of the cell empty around it.
const FIT: f32 = 0.875;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetKind {
    Shape,
    Morph,
    Bitmap,
    Text,
}

impl SheetKind {
    pub fn name(self) -> &'static str {
        match self {
            SheetKind::Shape => "shape",
            SheetKind::Morph => "morph",
            SheetKind::Bitmap => "bitmap",
            SheetKind::Text => "text",
        }
    }
}

/// One character (one ratio of a morph) on a sheet.
#[derive(Debug, Clone, Copy)]
pub struct SheetItem {
    pub id: CharacterId,
    pub kind: SheetKind,
    pub ratio: u16,
    /// Its bounds in its own twips.
    pub bounds: Bounds,
}

/// One cell: an item at one scale.
#[derive(Debug, Clone, Copy)]
pub struct SheetCell {
    pub item: SheetItem,
    pub scale: f32,
    /// The cell in page pixels.
    pub x: u32,
    pub y: u32,
    /// The character's twips to page twips (page pixels x 20), rounded the
    /// way a PlaceObject matrix stores it (16.16 scale, whole twips).
    pub matrix: Matrix,
}

/// Every item of the library, by character id.
pub fn items(lib: &Library) -> Vec<SheetItem> {
    let mut ids: Vec<CharacterId> = lib.ids().collect();
    ids.sort_unstable();
    let mut out = Vec::new();
    for id in ids {
        let kind = match lib.get(id) {
            Some(Character::Shape(_)) => SheetKind::Shape,
            Some(Character::Morph(_)) => SheetKind::Morph,
            Some(Character::Bitmap(_)) => SheetKind::Bitmap,
            Some(Character::Text(_)) => SheetKind::Text,
            _ => continue,
        };
        let ratios: &[u16] = if kind == SheetKind::Morph { &RATIOS } else { &[0] };
        for &ratio in ratios {
            out.push(SheetItem { id, kind, ratio, bounds: character_bounds(lib, id, ratio, false) });
        }
    }
    out
}

/// Items per row and rows per page.
pub fn grid() -> (u32, u32) {
    let per_row = (PAGE_W - GAP) / (3 * (CELL + GAP));
    let rows = (PAGE_H - GAP) / (CELL + GAP + LABEL);
    (per_row, rows)
}

pub fn page_count(items: &[SheetItem]) -> usize {
    let (per_row, rows) = grid();
    items.len().div_ceil((per_row * rows) as usize)
}

/// The cells of page `page` (0-based).
pub fn page(items: &[SheetItem], page: usize) -> Vec<SheetCell> {
    let (per_row, rows) = grid();
    let per_page = (per_row * rows) as usize;
    let mut out = Vec::new();
    for (n, item) in items.iter().skip(page * per_page).take(per_page).enumerate() {
        let (row, col) = (n as u32 / per_row, n as u32 % per_row);
        for (k, &scale) in SCALES.iter().enumerate() {
            let x = GAP + (col * 3 + k as u32) * (CELL + GAP);
            let y = GAP + row * (CELL + GAP + LABEL);
            out.push(SheetCell { item: *item, scale, x, y, matrix: cell_matrix(&item.bounds, scale, x, y) });
        }
    }
    out
}

fn cell_matrix(b: &Bounds, scale: f32, x: u32, y: u32) -> Matrix {
    let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
    let (w, h, cx, cy) = if w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite() {
        (w, h, (b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5)
    } else {
        (20.0, 20.0, 0.0, 0.0)
    };
    let cell = (CELL * 20) as f32;
    let k = ((cell / w).min(cell / h) * FIT * scale).min(32767.0);
    let k = (k * 65536.0).round() / 65536.0;
    let ox = (x * 20) as f32 + cell * 0.5;
    let oy = (y * 20) as f32 + cell * 0.5;
    Matrix { a: k, b: 0.0, c: 0.0, d: k, tx: (ox - k * cx).round(), ty: (oy - k * cy).round() }
}

/// Characters a sheet item needs defined first: bitmaps its fills use and
/// fonts its text uses.
pub fn dependencies(lib: &Library, id: CharacterId) -> Vec<CharacterId> {
    let mut out = Vec::new();
    let me = id;
    match lib.get(id) {
        Some(Character::Shape(s)) => out.extend(s.bitmap_deps.iter().copied()),
        Some(Character::Morph(m)) => {
            for (a, b) in &m.fills {
                for f in [a, b] {
                    if let FillStyle::Bitmap { id, .. } = f {
                        out.push(sibling(me, *id));
                    }
                }
            }
            for (a, b) in &m.lines {
                for l in [a, b] {
                    if let Some(FillStyle::Bitmap { id, .. }) = &l.fill {
                        out.push(sibling(me, *id));
                    }
                }
            }
        }
        Some(Character::Text(t)) => out.extend(t.records.iter().filter_map(|r| r.font).map(|f| sibling(me, f))),
        _ => {}
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The cell mask: a square of `CELL` pixels with its corner at 0, 0.
pub(crate) fn mask_shape() -> std::rc::Rc<crate::library::ShapeDef> {
    use flint_swf::{Rgba, ShapeRecord, ShapeStyles};
    let s = (CELL * 20) as i32;
    let styles = ShapeStyles { fills: vec![FillStyle::Solid(Rgba { r: 0, g: 0, b: 0, a: 255 })], lines: vec![] };
    let records = vec![
        ShapeRecord::StyleChange { move_to: Some((0, 0)), fill0: None, fill1: Some(1), line: None, new_styles: None },
        ShapeRecord::StraightEdge { dx: s, dy: 0 },
        ShapeRecord::StraightEdge { dx: 0, dy: s },
        ShapeRecord::StraightEdge { dx: -s, dy: 0 },
        ShapeRecord::StraightEdge { dx: 0, dy: -s },
    ];
    let b = Bounds::new(0.0, 0.0, s as f32, s as f32);
    std::rc::Rc::new(crate::library::ShapeDef::from_records(0, b, None, 0, &styles, &records))
}

impl Player {
    /// Requests every image, then (once all are in) draws sheet page
    /// `page` into this player's command list and submits it. Returns the
    /// page's cells, or None while images are still decoding. With `only`,
    /// the other characters' cells are left empty.
    pub fn render_sheet(&mut self, page_index: usize, only: Option<CharacterId>, viewport: Viewport) -> Option<Vec<SheetCell>> {
        if !self.request_all_images() {
            return None;
        }
        let items = items(&self.library);
        let cells = page(&items, page_index);
        self.begin_list(viewport, flint_swf::Rgb { r: 0xc8, g: 0xc8, b: 0xc8 });
        let mask = mask_shape();
        let to_px = Matrix::scale(0.05, 0.05);
        for c in cells.iter().filter(|c| only.is_none_or(|id| id == c.item.id)) {
            let at = Matrix::translate(c.x as f32, c.y as f32).mul(&to_px);
            self.push_command(Command::PushMask);
            self.draw_own_shape(ShapeKey::Own(0), &mask, &at);
            self.push_command(Command::ActivateMask);
            let m = to_px.mul(&c.matrix);
            self.draw_character(c.item.id, c.item.ratio, &m, &ColorTransform::IDENTITY);
            self.push_command(Command::DeactivateMask);
            self.draw_own_shape(ShapeKey::Own(0), &mask, &at);
            self.push_command(Command::PopMask);
        }
        self.submit();
        Some(cells)
    }
}

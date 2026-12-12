//! `flint-census sheet [--game <id|all>] [--out bench/out/sheets]` writes
//! each game's library contact sheet as SWFs, one per page, so Ruffle can
//! draw the same pages Flint's `sheet.html` does (`flint_core::sheet` is
//! the shared layout). A page SWF holds the definition tags its cells need,
//! copied as they are, a mask square per cell, a bitmap-filled rectangle
//! per bitmap, and PlaceObject2 tags; no scripts. `index.json` beside the
//! pages lists every page's cells.
//!
//! `flint-census frame1` prints, per game, whether scripts run before its
//! frame at 1500 ms is shown (the bench's "script-dependent" column).

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use flint_core::library::{Character, CharacterId, Library};
use flint_core::sheet::{self, SheetCell, SheetKind, CELL, PAGE_H, PAGE_W};
use flint_core::{Player, PlayerConfig};
use flint_swf::{StreamDecoder, TagRecord};

use crate::Entry;

/// Tags whose body starts with the character id they define or extend.
const DEFINE: &[u16] = &[
    2, 22, 32, 83, // DefineShape 1-4
    46, 84, // DefineMorphShape 1-2
    6, 21, 35, 90, 20, 36, // DefineBits*, DefineBitsLossless*
    10, 48, 75, 91, // DefineFont 1-4
    13, 62, 73, 88, // DefineFontInfo 1-2, DefineFontAlignZones, DefineFontName
    11, 33, // DefineText 1-2
];
const JPEG_TABLES: u16 = 8;

struct Writer {
    bytes: Vec<u8>,
    acc: u32,
    nbits: u32,
}

impl Writer {
    fn new() -> Writer {
        Writer { bytes: Vec::new(), acc: 0, nbits: 0 }
    }
    fn bits(&mut self, n: u32, v: i64) {
        for i in (0..n).rev() {
            self.acc = (self.acc << 1) | ((v >> i) & 1) as u32;
            self.nbits += 1;
            if self.nbits == 8 {
                self.bytes.push(self.acc as u8);
                self.acc = 0;
                self.nbits = 0;
            }
        }
    }
    fn align(&mut self) {
        if self.nbits > 0 {
            let n = 8 - self.nbits;
            self.bits(n, 0);
        }
    }
    fn u8(&mut self, v: u8) {
        self.align();
        self.bytes.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.align();
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.align();
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    /// Signed bits needed for all of `vs`.
    fn sbits(vs: &[i64]) -> u32 {
        vs.iter().map(|&v| 65 - (if v < 0 { !v } else { v }).leading_zeros()).max().unwrap_or(1).max(1)
    }
    fn rect(&mut self, x0: i64, x1: i64, y0: i64, y1: i64) {
        self.align();
        let n = Self::sbits(&[x0, x1, y0, y1]);
        self.bits(5, n as i64);
        for v in [x0, x1, y0, y1] {
            self.bits(n, v);
        }
        self.align();
    }
    /// Scale only (16.16) and translation, in twips.
    fn matrix(&mut self, sx: f32, sy: f32, tx: i64, ty: i64) {
        self.align();
        let (a, d) = ((sx as f64 * 65536.0).round() as i64, (sy as f64 * 65536.0).round() as i64);
        self.bits(1, 1);
        let n = Self::sbits(&[a, d]);
        self.bits(5, n as i64);
        self.bits(n, a);
        self.bits(n, d);
        self.bits(1, 0);
        let n = Self::sbits(&[tx, ty]);
        self.bits(5, n as i64);
        self.bits(n, tx);
        self.bits(n, ty);
        self.align();
    }
    fn tag(&mut self, code: u16, body: &[u8]) {
        self.align();
        self.u16((code << 6) | 0x3f);
        self.u32(body.len() as u32);
        self.bytes.extend_from_slice(body);
    }
}

/// DefineShape (1): a `w` x `h` twips rectangle at 0, 0 with one fill,
/// written by `fill` into the style array.
fn rect_shape(id: u16, w: i64, h: i64, fill: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut b = Writer::new();
    b.u16(id);
    b.rect(0, w, 0, h);
    b.u8(1);
    fill(&mut b);
    b.u8(0); // no line styles
    b.bits(4, 1); // fill index bits
    b.bits(4, 0); // line index bits
    // StyleChange: fill1 = 1, move to 0, 0.
    b.bits(1, 0);
    b.bits(5, 0b00101);
    b.bits(5, 1);
    b.bits(1, 0);
    b.bits(1, 0);
    b.bits(1, 1);
    for (dx, dy) in [(w, 0), (0, h), (-w, 0), (0, -h)] {
        let n = Writer::sbits(&[dx, dy]).max(2);
        b.bits(1, 1);
        b.bits(1, 1);
        b.bits(4, (n - 2) as i64);
        b.bits(1, 1);
        b.bits(n, dx);
        b.bits(n, dy);
    }
    b.bits(6, 0);
    b.align();
    b.bytes
}

/// PlaceObject2 with a character and matrix, and a ratio or clip depth.
fn place(depth: u16, id: u16, c: &flint_core::geom::Matrix, ratio: Option<u16>, clip: Option<u16>) -> Vec<u8> {
    let mut b = Writer::new();
    let flags = 0x02 | 0x04 | if ratio.is_some() { 0x10 } else { 0 } | if clip.is_some() { 0x40 } else { 0 };
    b.u8(flags);
    b.u16(depth);
    b.u16(id);
    b.matrix(c.a, c.d, c.tx as i64, c.ty as i64);
    if let Some(r) = ratio {
        b.u16(r);
    }
    if let Some(cd) = clip {
        b.u16(cd);
    }
    b.bytes
}

fn records(bytes: &[u8]) -> Result<(u8, Vec<TagRecord>), String> {
    let mut d = StreamDecoder::new();
    d.push(bytes).map_err(|e| e.to_string())?;
    d.finish().map_err(|e| e.to_string())?;
    let version = d.header().ok_or("no header")?.version;
    let mut out = Vec::new();
    while let Some(t) = d.next_tag() {
        out.push(t);
    }
    Ok((version, out))
}

fn load(bytes: &[u8]) -> Result<Player, String> {
    let mut p = Player::new(PlayerConfig::default());
    p.push_bytes(bytes).map_err(|e| e.to_string())?;
    p.finish_bytes().map_err(|e| e.to_string())?;
    Ok(p)
}

fn page_swf(
    version: u8,
    lib: &Library,
    defs: &HashMap<u16, Vec<&TagRecord>>,
    tables: Option<&TagRecord>,
    cells: &[SheetCell],
) -> Vec<u8> {
    let mut need = BTreeSet::new();
    for c in cells {
        for d in sheet::dependencies(lib, c.item.id) {
            need.insert(d);
        }
        need.insert(c.item.id);
    }
    let max_id = lib.ids().max().unwrap_or(0);
    let mask_id = max_id as u16 + 1;
    let mut t = Writer::new();
    t.tag(69, &0u32.to_le_bytes()); // FileAttributes: AS1/2, no network
    t.tag(9, &[0xc8, 0xc8, 0xc8]); // SetBackgroundColor
    if let Some(tb) = tables {
        t.tag(tb.code, &tb.data);
    }
    // Definitions in the movie's order (fonts before texts, bitmaps
    // before the shapes that fill with them).
    let mut order: Vec<&TagRecord> = need.iter().filter_map(|id| defs.get(&(*id as u16))).flatten().copied().collect();
    order.sort_by_key(|r| r.offset);
    for r in order {
        t.tag(r.code, &r.data);
    }
    let s = (CELL * 20) as i64;
    t.tag(2, &rect_shape(mask_id, s, s, |b| {
        b.u8(0);
        b.bytes.extend_from_slice(&[0, 0, 0]);
    }));
    let mut bitmap_shapes: HashMap<CharacterId, u16> = HashMap::new();
    let mut next = mask_id + 1;
    for c in cells {
        if c.item.kind != SheetKind::Bitmap || bitmap_shapes.contains_key(&c.item.id) {
            continue;
        }
        let Some(Character::Bitmap(bm)) = lib.get(c.item.id) else { continue };
        let (w, h) = (bm.width.get() as i64 * 20, bm.height.get() as i64 * 20);
        let id = c.item.id;
        t.tag(2, &rect_shape(next, w.max(20), h.max(20), |b| {
            b.u8(0x43); // clipped, not smoothed
            b.u16(id as u16);
            b.matrix(20.0, 20.0, 0, 0);
        }));
        bitmap_shapes.insert(c.item.id, next);
        next += 1;
    }
    for (n, c) in cells.iter().enumerate() {
        // Mask at 3n+1, content at 3n+2, clip depth 3n+3 (left empty): the
        // pinned Ruffle (2021) ends a clip at depth >= clip depth, Flash at
        // depth > clip depth; this layout reads the same in both.
        let d = (n * 3 + 1) as u16;
        let at = flint_core::geom::Matrix::translate((c.x * 20) as f32, (c.y * 20) as f32);
        t.tag(26, &place(d, mask_id, &at, None, Some(d + 2)));
        let id = bitmap_shapes.get(&c.item.id).copied().unwrap_or(c.item.id as u16);
        let ratio = (c.item.kind == SheetKind::Morph).then_some(c.item.ratio);
        t.tag(26, &place(d + 1, id, &c.matrix, ratio, None));
    }
    t.tag(1, &[]);
    t.tag(0, &[]);
    let mut h = Writer::new();
    h.bytes.extend_from_slice(b"FWS");
    h.u8(version.max(8));
    h.u32(0);
    h.rect(0, PAGE_W as i64 * 20, 0, PAGE_H as i64 * 20);
    h.u16(1 << 8); // 1 fps: the page never changes, so redraw rarely
    h.u16(1);
    h.bytes.extend_from_slice(&t.bytes);
    let len = h.bytes.len() as u32;
    h.bytes[4..8].copy_from_slice(&len.to_le_bytes());
    h.bytes
}

pub fn sheets(list: &[Entry], game: &str, out: &Path) -> Result<bool, String> {
    let mut ok = true;
    for e in list.iter().filter(|e| game == "all" || e.id == game) {
        let bytes = std::fs::read(&e.path).map_err(|err| format!("{}: {err}", e.path.display()))?;
        let r = (|| -> Result<usize, String> {
            let (version, recs) = records(&bytes)?;
            let mut defs: HashMap<u16, Vec<&TagRecord>> = HashMap::new();
            let mut tables = None;
            for r in &recs {
                if r.code == JPEG_TABLES && tables.is_none() {
                    tables = Some(r);
                } else if DEFINE.contains(&r.code) && r.data.len() >= 2 {
                    defs.entry(u16::from_le_bytes([r.data[0], r.data[1]])).or_default().push(r);
                }
            }
            let player = load(&bytes)?;
            let lib = player.library();
            let items = sheet::items(lib);
            let pages = sheet::page_count(&items);
            let dir = out.join(&e.id);
            std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
            let mut index = Vec::new();
            for p in 0..pages {
                let cells = sheet::page(&items, p);
                let swf = page_swf(version, lib, &defs, tables, &cells);
                std::fs::write(dir.join(format!("{p}.swf")), swf).map_err(|err| err.to_string())?;
                index.push(serde_json::json!(cells
                    .iter()
                    .map(|c| serde_json::json!({
                        "id": c.item.id, "kind": c.item.kind.name(), "ratio": c.item.ratio,
                        "scale": c.scale, "x": c.x, "y": c.y,
                    }))
                    .collect::<Vec<_>>()));
            }
            let json = serde_json::json!({ "game": e.id, "width": PAGE_W, "height": PAGE_H, "cell": CELL, "pages": index });
            std::fs::write(dir.join("index.json"), json.to_string()).map_err(|err| err.to_string())?;
            Ok(pages)
        })();
        match r {
            Ok(n) => println!("{:40} {n} pages", e.id),
            Err(why) => {
                ok = false;
                println!("FAIL  {}: {why}", e.id);
            }
        }
    }
    Ok(ok)
}

fn push(why: &mut Vec<String>, s: String) {
    if why.len() < 3 && !why.contains(&s) {
        why.push(s);
    }
}

fn walk(lib: &Library, t: &flint_core::timeline::Timeline, frames: u16, depth: u32, why: &mut Vec<String>) {
    if depth > 32 || why.len() >= 3 {
        return;
    }
    for (_, span) in t.spans() {
        if span.start >= frames {
            continue;
        }
        if !span.clip_actions.is_empty() {
            push(why, format!("clip actions on {}", span.character));
        }
        if let Some(Character::Sprite(s)) = lib.get(span.character) {
            let n = s.frame_actions.iter().take(frames as usize).filter(|a| !a.is_empty()).count();
            if n > 0 {
                push(why, format!("sprite {}", s.id));
            }
            walk(lib, &s.timeline, frames, depth + 1, why);
        }
    }
}

/// Why scripts decide the frame shown at `at_ms`: AS3, DoInitAction, or
/// DoAction / clip actions on the frames reached by then. Empty if none.
pub fn script_reasons(bytes: &[u8], at_ms: f64) -> Result<Vec<String>, String> {
    let (_, recs) = records(bytes)?;
    if recs.iter().any(|r| r.code == 82 || r.code == 72) {
        return Ok(vec!["AS3".into()]);
    }
    let p = load(bytes)?;
    let rate = p.header().map(|h| h.frame_rate).unwrap_or(24.0).max(1.0) as f64;
    let frames = ((at_ms / 1000.0 * rate).floor() as u16).saturating_add(1);
    let mut why = Vec::new();
    if p.has_init_actions() {
        why.push("DoInitAction".into());
    }
    let root = p.root_timeline();
    let n: Vec<usize> = root
        .frame_actions
        .iter()
        .take(frames as usize)
        .enumerate()
        .filter(|(_, a)| !a.is_empty())
        .map(|(i, _)| i + 1)
        .collect();
    if !n.is_empty() {
        why.push(format!("root frame {}", n[0]));
    }
    walk(p.library(), &root.timeline, frames, 0, &mut why);
    Ok(why)
}

pub fn frame1(list: &[Entry], out: &Path) -> Result<bool, String> {
    let mut map = serde_json::Map::new();
    for e in list {
        let bytes = std::fs::read(&e.path).map_err(|err| format!("{}: {err}", e.path.display()))?;
        let why = script_reasons(&bytes, 1500.0)?;
        println!("{:40} {}", e.id, if why.is_empty() { "none".into() } else { why.join(", ") });
        map.insert(e.id.clone(), serde_json::json!(why));
    }
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    std::fs::write(out, serde_json::Value::Object(map).to_string()).map_err(|err| err.to_string())?;
    Ok(true)
}

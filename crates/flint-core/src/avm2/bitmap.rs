//! BitmapData. Its pixels are a bitmap character of their own number, so
//! Bitmaps and bitmap fills draw it like any other; the renderer takes a
//! changed one in again when it is next drawn.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use flint_avm2::builtins::byte_array;
use flint_avm2::object::Ty;
use flint_avm2::{Avm2, Cx, NativeData, ObjRef, Pack, Res, Value};

use super::{State, display, geom, node_of, pl, st};
use crate::avm::{EMPTY_SPRITE, argb_premultiplied, argb_straight};
use crate::bitmap::{BitmapSource, composite};
use crate::display::{ClipState, Node, NodeKind};
use crate::library::{Character, CharacterId};
use crate::render::{BitmapHandle, BitmapOp, Comparison, Matrix, Threshold};
use crate::{ColorTransform, DrawSource, Drawer, Player, Rgba8Image};

/// The high half of the numbers scripts' bitmaps have.
pub const SCRIPT_SWF: CharacterId = 0xFFFF_0000;

const U: Res<Value> = Ok(Value::Undefined);

/// The numbers in use, and what each belongs to.
#[derive(Default)]
pub struct Ids {
    owners: HashMap<CharacterId, ObjRef>,
    free: Vec<CharacterId>,
    last: u32,
    /// Bytes of pixels made since the last collection.
    fresh: usize,
}

impl Ids {
    /// Enough pixels were made for a collection to be worth it.
    pub fn grown(&self) -> bool {
        self.fresh > 48 << 20 || self.owners.len() > 60_000
    }
}

/// Frees the pixels of BitmapDatas that are gone, unless a shape still has
/// them as its fill.
pub fn sweep(p: &mut Player, s: &mut State, avm: &Avm2) {
    s.bitmaps.fresh = 0;
    let dead: Vec<CharacterId> = s.bitmaps.owners.iter().filter(|(_, o)| avm.heap.try_get(**o).is_none()).map(|(i, _)| *i).collect();
    if dead.is_empty() {
        return;
    }
    let mut used = HashSet::new();
    for id in p.tree.ids() {
        let Some(n) = p.tree.get(id) else {
            continue;
        };
        if let NodeKind::Bitmap(b) = n.kind {
            used.insert(b);
        }
        if let Some(d) = &n.script.drawing {
            used.extend(d.current().bitmap_deps.iter().copied());
        }
    }
    for id in dead {
        if !used.contains(&id) {
            s.bitmaps.owners.remove(&id);
            release(p, id);
            s.bitmaps.free.push(id);
        }
    }
}

fn release(p: &mut Player, id: CharacterId) {
    p.script_bitmaps.remove(&id);
    p.stale_bitmaps.remove(&id);
    p.gpu_bitmaps.remove(&id);
    p.smooth_bitmaps.remove(&id);
    if p.bitmap_handles.contains_key(&id) {
        p.drop_bitmap_handle(id);
    }
    p.library.remove(id);
}

/// Has a class's linked picture decoded before its frame runs.
pub fn preload(cx: &mut Cx, ch: CharacterId) {
    let p = pl(cx);
    let Some(b) = p.library.bitmap(ch).cloned() else {
        return;
    };
    if !b.request(p.config.image_decoder.as_mut()) && !p.pending_images.contains(&ch) {
        p.pending_images.push(ch);
    }
}

/// The bitmap's number, unless it is disposed of (or no bitmap).
pub fn id_of(cx: &Cx, v: &Value) -> Option<CharacterId> {
    match cx.avm.heap.get(v.obj()?).native {
        NativeData::Bitmap(id) if id != 0 => Some(id),
        _ => None,
    }
}

fn me(cx: &mut Cx, t: &Value) -> Res<CharacterId> {
    match id_of(cx, t) {
        Some(i) => Ok(i),
        None => Err(cx.arg_error(2015, "Invalid BitmapData.")),
    }
}

/// Gives a BitmapData its pixels.
fn attach(cx: &mut Cx, t: &Value, img: Rc<Rgba8Image>, transparent: bool) -> Res<()> {
    let Some(o) = t.obj() else {
        return Ok(());
    };
    let s = st(cx);
    s.bitmaps.fresh += img.premultiplied.len();
    let id = match s.bitmaps.free.pop() {
        Some(i) => i,
        None => {
            if s.bitmaps.last >= 0xFFF0 {
                return Err(cx.arg_error(2015, "Invalid BitmapData."));
            }
            s.bitmaps.last += 1;
            SCRIPT_SWF | s.bitmaps.last
        }
    };
    st(cx).bitmaps.owners.insert(id, o);
    let p = pl(cx);
    p.library.insert(id, Character::Bitmap(Rc::new(BitmapSource::shared(id, img))));
    p.script_bitmaps.insert(id, transparent);
    cx.avm.heap.get_mut(o).native = NativeData::Bitmap(id);
    Ok(())
}

fn new_data(cx: &mut Cx, img: Rgba8Image, transparent: bool) -> Res<Value> {
    let c = cx.avm.native_class("BitmapData");
    let o = cx.allocate(c)?;
    attach(cx, &o, Rc::new(img), transparent)?;
    Ok(o)
}

fn symbol_image(cx: &mut Cx, ch: CharacterId) -> Option<Rc<Rgba8Image>> {
    preload(cx, ch);
    pl(cx).library_pixels(ch)
}

/// A BitmapData of a library picture.
pub fn from_library(cx: &mut Cx, ch: CharacterId) -> Res<Value> {
    match symbol_image(cx, ch) {
        Some(i) => {
            let c = cx.avm.native_class("BitmapData");
            let o = cx.allocate(c)?;
            attach(cx, &o, i, true)?;
            Ok(o)
        }
        None => Ok(Value::Null),
    }
}

fn construct(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let c = cx.avm.class_of(t);
    let supers = cx.avm.class(c).supers.clone();
    let symbol = supers.iter().rev().find_map(|s| st(cx).symbols.get(s).copied());
    if let Some(img) = symbol.and_then(|s| symbol_image(cx, s)) {
        attach(cx, t, img, true)?;
        return U;
    }
    let (w, h) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?);
    let transparent = cx.boolean(a, 2, true);
    let fill = cx.uint(a, 3, 0xFFFF_FFFF)?;
    if w <= 0 || h <= 0 || w > 8191 || h > 8191 || w as i64 * h as i64 > 16_777_215 {
        return Err(cx.arg_error(2015, "Invalid BitmapData."));
    }
    let c = argb_premultiplied(if transparent { fill } else { fill | 0xFF00_0000 });
    let n = w as usize * h as usize;
    let premultiplied = if c == [0; 4] { vec![0; n * 4] } else { c.repeat(n) };
    attach(cx, t, Rc::new(Rgba8Image { width: w as u32, height: h as u32, premultiplied }), transparent)?;
    U
}

impl Player {
    pub(crate) fn sync_bitmap(&mut self, id: CharacterId) {
        if !self.gpu_bitmaps.remove(&id) {
            return;
        }
        if let (Some(b), Some(h), Some(backend)) = (self.library.bitmap(id), self.bitmap_handles.get(&id), &mut self.backend) {
            b.edit(|img| {
                let read = backend.read_bitmap(*h, img);
                debug_assert!(read, "a writable texture must support readback");
            });
        }
    }

    fn texture(&mut self, id: CharacterId) -> Option<BitmapHandle> {
        Drawer { p: self, view_scale: 1., view: Matrix::IDENTITY }.bitmap(id)
    }

    fn gpu_edit(&mut self, id: CharacterId, clip: [i32; 4], op: BitmapOp<'_>) -> bool {
        if clip[0] >= clip[2] || clip[1] >= clip[3] {
            return true;
        }
        let Some(dest) = self.texture(id) else { return false };
        if !self.backend.as_mut().is_some_and(|b| b.edit_bitmap(dest, clip, op)) {
            return false;
        }
        self.bitmap_written(id);
        true
    }

    fn bitmap_written(&mut self, id: CharacterId) {
        self.gpu_bitmaps.insert(id);
        self.needs_draw = true;
        self.image_epoch = self.image_epoch.wrapping_add(1);
    }

    fn gpu_blit(&mut self, id: CharacterId, src: CharacterId, r: [i32; 4], transform: Matrix, color: ColorTransform,
                smooth: bool, blend: Option<flint_swf::BlendMode>) -> bool {
        let Some(source) = self.texture(src) else { return false };
        self.gpu_edit(id, r, BitmapOp::Blit { source, transform, color, smooth, blend })
    }
}

fn color_transform(c: [f64; 8]) -> ColorTransform {
    let c = c.map(|v| v as f32);
    ColorTransform { mult: [c[0], c[1], c[2], c[3]], add: [c[4], c[5], c[6], c[7]] }
}

fn image(cx: &mut Cx, id: CharacterId) -> Rc<Rgba8Image> {
    pl(cx).sync_bitmap(id);
    let none = || Rc::new(Rgba8Image { width: 0, height: 0, premultiplied: Vec::new() });
    pl(cx).library.bitmap(id).and_then(|b| b.image()).unwrap_or_else(none)
}

fn size(cx: &mut Cx, id: CharacterId) -> (i32, i32) {
    pl(cx).library.bitmap(id).map_or((0, 0), |b| (b.width.get() as i32, b.height.get() as i32))
}

fn transparent(cx: &mut Cx, id: CharacterId) -> bool {
    pl(cx).script_bitmaps.get(&id).copied().unwrap_or(true)
}

/// Changes pixels.
fn edit(cx: &mut Cx, id: CharacterId, f: impl FnOnce(&mut Rgba8Image)) {
    let p = pl(cx);
    p.sync_bitmap(id);
    if p.library.bitmap(id).is_some_and(|b| b.edit(f)) && p.bitmap_handles.contains_key(&id) {
        p.stale_bitmaps.insert(id);
        p.image_epoch = p.image_epoch.wrapping_add(1);
    }
}

fn at(i: &Rgba8Image, x: i32, y: i32) -> [u8; 4] {
    let o = (y as usize * i.width as usize + x as usize) * 4;
    i.premultiplied[o..o + 4].try_into().unwrap()
}

fn put(i: &mut Rgba8Image, x: i32, y: i32, c: [u8; 4]) {
    let o = (y as usize * i.width as usize + x as usize) * 4;
    i.premultiplied[o..o + 4].copy_from_slice(&c);
}

fn inside(i: &Rgba8Image, x: i32, y: i32) -> bool {
    x >= 0 && y >= 0 && x < i.width as i32 && y < i.height as i32
}

/// A Rectangle argument as x0, y0, x1, y1 in whole pixels.
fn rect_arg(cx: &mut Cx, a: &[Value], i: usize, name: &str) -> Res<[i32; 4]> {
    match a.get(i).and_then(|v| geom::read_rect(cx, v)) {
        Some([x, y, w, h]) => {
            let (x0, y0) = (x as i32, y as i32);
            Ok([x0, y0, x0.saturating_add(w as i32), y0.saturating_add(h as i32)])
        }
        None => Err(cx.null_param(name)),
    }
}

fn point_arg(cx: &mut Cx, a: &[Value], i: usize, name: &str) -> Res<(i32, i32)> {
    match a.get(i).and_then(|v| geom::read_point(cx, v)) {
        Some((x, y)) => Ok((x as i32, y as i32)),
        None => Err(cx.null_param(name)),
    }
}

fn data_arg(cx: &mut Cx, a: &[Value], i: usize, name: &str) -> Res<CharacterId> {
    match a.get(i) {
        Some(v @ Value::Obj(_)) => me(cx, v),
        _ => Err(cx.null_param(name)),
    }
}

fn clip(r: [i32; 4], w: i32, h: i32) -> [i32; 4] {
    [r[0].clamp(0, w), r[1].clamp(0, h), r[2].clamp(0, w), r[3].clamp(0, h)]
}

/// The part of a source rectangle that is in the source and, moved to
/// `to`, in the target.
fn overlap(r: [i32; 4], src: (i32, i32), to: (i32, i32), dst: (i32, i32)) -> ([i32; 4], (i32, i32)) {
    let (dx, dy) = (to.0.saturating_sub(r[0]), to.1.saturating_sub(r[1]));
    let x0 = r[0].max(0).max(0i32.saturating_sub(dx));
    let y0 = r[1].max(0).max(0i32.saturating_sub(dy));
    let x1 = r[2].min(src.0).min(dst.0.saturating_sub(dx)).max(x0);
    let y1 = r[3].min(src.1).min(dst.1.saturating_sub(dy)).max(y0);
    ([x0, y0, x1, y1], (dx, dy))
}

fn over(d: [u8; 4], s: [u8; 4]) -> [u8; 4] {
    let k = 255 - s[3] as u32;
    std::array::from_fn(|i| (s[i] as u32 + (d[i] as u32 * k + 127) / 255).min(255) as u8)
}

fn copy_pixels(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let id = me(cx, t)?;
    let src_id = data_arg(cx, a, 0, "sourceBitmapData")?;
    let r = rect_arg(cx, a, 1, "sourceRect")?;
    let to = point_arg(cx, a, 2, "destPoint")?;
    let alpha = match a.get(3) {
        Some(v @ Value::Obj(_)) => {
            let id = me(cx, v)?;
            let at = a.get(4).and_then(|v| geom::read_point(cx, v)).unwrap_or((0.0, 0.0));
            Some((image(cx, id), transparent(cx, id), at.0 as i32, at.1 as i32))
        }
        _ => None,
    };
    let merge = cx.boolean(a, 5, false);
    let src_t = transparent(cx, src_id);
    let dst_t = transparent(cx, id);
    let (q, (dx, dy)) = overlap(r, size(cx, src_id), to, size(cx, id));
    if q[2] <= q[0] || q[3] <= q[1] {
        return U;
    }
    if alpha.is_none() {
        let blend = (src_t && (merge || !dst_t)).then_some(flint_swf::BlendMode::Normal);
        let area = [q[0] + dx, q[1] + dy, q[2] + dx, q[3] + dy];
        let m = Matrix::translate(dx as f32, dy as f32);
        if pl(cx).gpu_blit(id, src_id, area, m, ColorTransform::IDENTITY, false, blend) {
            return U;
        }
    }
    let src = image(cx, src_id);
    edit(cx, id, |d| {
        if let Some((al, al_t, ax, ay)) = alpha {
            for y in q[1]..q[3] {
                for x in q[0]..q[2] {
                    let mut c = at(&src, x, y);
                    if al_t {
                        let (px, py) = (x - r[0] + ax, y - r[1] + ay);
                        if !inside(&al, px, py) {
                            continue;
                        }
                        let m = at(&al, px, py)[3] as u32;
                        if m != 255 {
                            c = c.map(|v| ((v as u32 * m) >> 8) as u8);
                        }
                    }
                    let c = if merge || !dst_t { over(at(d, x + dx, y + dy), c) } else { c };
                    put(d, x + dx, y + dy, c);
                }
            }
            return;
        }
        let blend = src_t && (merge || !dst_t);
        let n = (q[2] - q[0]) as usize;
        for y in q[1]..q[3] {
            let s = (y as usize * src.width as usize + q[0] as usize) * 4;
            let o = ((y + dy) as usize * d.width as usize + (q[0] + dx) as usize) * 4;
            let s = &src.premultiplied[s..s + n * 4];
            let o = &mut d.premultiplied[o..o + n * 4];
            if !blend {
                o.copy_from_slice(s);
                continue;
            }
            for (o, s) in o.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
                match s[3] {
                    0 => {}
                    255 => o.copy_from_slice(s),
                    _ => {
                        let c = over([o[0], o[1], o[2], o[3]], [s[0], s[1], s[2], s[3]]);
                        o.copy_from_slice(&c);
                    }
                }
            }
        }
    });
    U
}

fn transform(c: u32, t: &[f64; 8]) -> u32 {
    let f = |shift: u32, i: usize| {
        let m = (t[i] * 256.0) as i64;
        (((c >> shift & 0xff) as i64 * m >> 8) + t[i + 4] as i64).clamp(0, 255) as u32
    };
    f(24, 3) << 24 | f(16, 0) << 16 | f(8, 1) << 8 | f(0, 2)
}

/// Sample a bitmap at pixel coordinates. Interpolate premultiplied colors
/// so transparent pixels at the edge of a sprite do not leave a dark fringe.
fn sample(src: &Rgba8Image, x: f32, y: f32, smooth: bool) -> [u8; 4] {
    if !smooth {
        return at(src, x as i32, y as i32);
    }
    let x = (x - 0.5).max(0.0);
    let y = (y - 0.5).max(0.0);
    let (ix, iy) = (x as i32, y as i32);
    let x1 = (ix + 1).min(src.width as i32 - 1);
    let y1 = (iy + 1).min(src.height as i32 - 1);
    let (fx, fy) = (((x - ix as f32) * 256.) as u32, ((y - iy as f32) * 256.) as u32);
    let a = at(src, ix, iy);
    let b = at(src, x1, iy);
    let c = at(src, ix, y1);
    let d = at(src, x1, y1);
    std::array::from_fn(|i| {
        let top = a[i] as u32 * (256 - fx) + b[i] as u32 * fx;
        let bottom = c[i] as u32 * (256 - fx) + d[i] as u32 * fx;
        ((top * (256 - fy) + bottom * fy + 32768) >> 16) as u8
    })
}

fn draw(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let id = me(cx, t)?;
    let Some(src @ Value::Obj(_)) = a.first().cloned() else {
        return Err(cx.null_param("source"));
    };
    let m = a.get(1).and_then(|v| geom::read_matrix(cx, v));
    let ct = a.get(2).and_then(|v| geom::read_cxform(cx, v));
    let blend = cx.opt_str(a, 3)?.and_then(|s| display::blend_named(&s.to_string())).unwrap_or_default();
    let clip_r = a.get(4).and_then(|v| geom::read_rect(cx, v));
    let (w, h) = size(cx, id);
    let opaque = !transparent(cx, id);
    let source = match (node_of(cx, &src), id_of(cx, &src)) {
        (Some(n), _) => DrawSource::Node(n),
        (_, Some(b)) => DrawSource::Bitmap(b),
        _ => return U,
    };
    // Direct blits skip the offscreen layer used for display subtrees.
    let bmp = match source {
        DrawSource::Bitmap(b) => Some(b),
        DrawSource::Node(n) => match pl(cx).tree.get(n).map(|n| n.kind) {
            Some(NodeKind::Bitmap(b)) => Some(b),
            _ => None,
        },
    };
    let shift = m.unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let r = match clip_r {
        Some([x, y, cw, ch]) => clip([x.round() as i32, y.round() as i32, (x + cw).round() as i32, (y + ch).round() as i32], w, h),
        None => [0, 0, w, h],
    };
    if r[0] >= r[2] || r[1] >= r[3] || bmp == Some(display::NO_BITMAP) {
        return U;
    }
    let color = ct.map_or(ColorTransform::IDENTITY, color_transform);
    if let Some(b) = bmp {
        let [a0, b0, c, d, tx, ty] = shift.map(|v| v as f32);
        let m = Matrix { a: a0, b: b0, c, d, tx, ty };
        let smooth = cx.boolean(a, 5, false);
        if blend == flint_swf::BlendMode::Normal && pl(cx).gpu_blit(id, b, r, m, color, smooth, Some(blend)) {
            return U;
        }
    } else if blend == flint_swf::BlendMode::Normal {
        let p = pl(cx);
        let list = p.image_list(w as u32, h as u32, source, shift.map(|v| v as f32), color);
        if p.gpu_edit(id, r, BitmapOp::Draw(&list)) {
            return U;
        }
    }
    if let (Some(b), true) = (bmp, shift[..4] == [1.0, 0.0, 0.0, 1.0] && shift[4].fract() == 0.0 && shift[5].fract() == 0.0) {
        let s = image(cx, b);
        let r = [0, 0, s.width as i32, s.height as i32];
        let (mut q, (dx, dy)) = overlap(r, (r[2], r[3]), (shift[4] as i32, shift[5] as i32), (w, h));
        if let Some([x, y, cw, ch]) = clip_r {
            q = [
                q[0].max(x.round() as i32 - dx),
                q[1].max(y.round() as i32 - dy),
                q[2].min((x + cw).round() as i32 - dx),
                q[3].min((y + ch).round() as i32 - dy),
            ];
        }
        edit(cx, id, |d| {
            for y in q[1]..q[3] {
                for x in q[0]..q[2] {
                    let mut c = at(&s, x, y);
                    if let Some(t) = &ct {
                        c = argb_premultiplied(transform(argb_straight(&c), t));
                    }
                    let mut o = at(d, x + dx, y + dy);
                    if blend == flint_swf::BlendMode::Normal {
                        o = over(o, c);
                    } else {
                        composite(blend, &mut o, &c);
                    }
                    if opaque {
                        o[3] = 255;
                    }
                    put(d, x + dx, y + dy, o);
                }
            }
        });
        return U;
    }
    // A sprite transformed into a CPU-backed surface only touches its
    // transformed bounds. Sending the whole destination through WebGL and
    // reading it back per sprite stalls the browser on bitmap-heavy games.
    if let Some(b) = bmp {
        let smooth = cx.boolean(a, 5, false);
        let src = image(cx, b);
        let [a, b, c, d, tx, ty] = shift.map(|v| v as f32);
        let matrix = crate::geom::Matrix { a, b, c, d, tx, ty };
        let Some(inv) = matrix.invert() else { return U };
        let (sw, sh) = (src.width as f32, src.height as f32);
        let bounds = crate::geom::Bounds::new(0., 0., sw, sh).transform(&matrix);
        let x0 = r[0].max(bounds.x0.floor() as i32);
        let y0 = r[1].max(bounds.y0.floor() as i32);
        let x1 = r[2].min(bounds.x1.ceil() as i32);
        let y1 = r[3].min(bounds.y1.ceil() as i32);
        if x0 >= x1 || y0 >= y1 { return U }
        edit(cx, id, |dst| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let (sx, sy) = inv.apply(x as f32 + 0.5, y as f32 + 0.5);
                    if !(sx >= 0. && sx < sw && sy >= 0. && sy < sh) { continue }
                    let mut s = sample(&src, sx, sy, smooth);
                    if let Some(t) = &ct {
                        s = argb_premultiplied(transform(argb_straight(&s), t));
                    }
                    if blend == flint_swf::BlendMode::Normal && s[3] == 0 { continue }
                    let mut o = at(dst, x, y);
                    if blend == flint_swf::BlendMode::Normal { o = over(o, s); }
                    else { composite(blend, &mut o, &s); }
                    if opaque { o[3] = 255; }
                    put(dst, x, y, o);
                }
            }
        });
        return U;
    }
    let Some(img) = pl(cx).draw_image(w as u32, h as u32, source, shift.map(|v| v as f32), color) else {
        return U;
    };
    edit(cx, id, |d| {
        for y in r[1]..r[3] {
            for x in r[0]..r[2] {
                let s = at(&img, x, y);
                if s[3] == 0 && blend == flint_swf::BlendMode::Normal {
                    continue;
                }
                let mut o = at(d, x, y);
                composite(blend, &mut o, &s);
                if opaque {
                    o[3] = 255;
                }
                put(d, x, y, o);
            }
        }
    });
    U
}

fn apply_filter(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let id = me(cx, t)?;
    let src = data_arg(cx, a, 0, "sourceBitmapData")?;
    let r = rect_arg(cx, a, 1, "sourceRect")?;
    let to = point_arg(cx, a, 2, "destPoint")?;
    let Some(f) = (match a.get(3) {
        Some(v) => geom::filter_of(cx, v)?,
        None => None,
    }) else {
        return Err(cx.null_param("filter"));
    };
    let (sw, sh) = size(cx, src);
    let q = clip(r, sw, sh);
    let (w, h) = size(cx, id);
    let opaque = !transparent(cx, id);
    if q[2] <= q[0] || q[3] <= q[1] {
        return U;
    }
    let p = pl(cx);
    if let Some(source) = p.texture(src) {
        let (px, py) = crate::filter_padding(std::slice::from_ref(&f));
        let padding = (px.ceil() as u32, py.ceil() as u32);
        let op = BitmapOp::Filter { source, rect: q, dest: to, padding, filter: &f, opaque };
        if p.gpu_edit(id, [0, 0, w, h], op) {
            return U;
        }
    }
    let s = image(cx, src);
    if let flint_swf::Filter::ColorMatrix { matrix: m } = &f {
        let (q, (dx, dy)) = overlap(q, (s.width as i32, s.height as i32), to, (w, h));
        edit(cx, id, |d| {
            for y in q[1]..q[3] {
                for x in q[0]..q[2] {
                    let c = argb_straight(&at(&s, x, y));
                    let v = [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32, (c >> 24) as f32];
                    let o: [u32; 4] = std::array::from_fn(|i| {
                        let k = &m[i * 5..i * 5 + 5];
                        (k[0] * v[0] + k[1] * v[1] + k[2] * v[2] + k[3] * v[3] + k[4]).clamp(0.0, 255.0) as u32
                    });
                    let al = if opaque { 255 } else { o[3] };
                    put(d, x + dx, y + dy, argb_premultiplied(al << 24 | o[0] << 16 | o[1] << 8 | o[2]));
                }
            }
        });
        return U;
    }
    // The renderer does the rest: a bitmap with the filter on it, drawn
    // where the result goes.
    let mut part = Rgba8Image { width: (q[2] - q[0]) as u32, height: (q[3] - q[1]) as u32, premultiplied: Vec::new() };
    for y in q[1]..q[3] {
        let o = (y as usize * s.width as usize + q[0] as usize) * 4;
        part.premultiplied.extend_from_slice(&s.premultiplied[o..o + part.width as usize * 4]);
    }
    let held = new_data(cx, part, true)?;
    let Some(tmp) = id_of(cx, &held) else {
        return U;
    };
    let p = pl(cx);
    let mut root = Node::new(NodeKind::Clip(ClipState { sprite: EMPTY_SPRITE, frame: 1, playing: false }), 0);
    root.list = Some(Vec::new());
    let root = p.tree.add_orphan(root);
    let mut n = Node::new(NodeKind::Bitmap(tmp), 0);
    n.filters = vec![f];
    let n = p.tree.add_orphan(n);
    p.tree.link(root, n, 0);
    let m = [1.0, 0.0, 0.0, 1.0, to.0 as f32, to.1 as f32];
    let img = p.draw_image(w as u32, h as u32, DrawSource::Node(root), m, ColorTransform::IDENTITY);
    p.tree.free_one(n);
    p.tree.free_one(root);
    if let Some(img) = img {
        edit(cx, id, |d| {
            let blank = d.premultiplied.iter().all(|b| *b == 0);
            for (o, s) in d.premultiplied.chunks_exact_mut(4).zip(img.premultiplied.chunks_exact(4)) {
                if s[3] != 0 || blank {
                    if opaque {
                        let c = over([o[0], o[1], o[2], 255], [s[0], s[1], s[2], s[3]]);
                        o.copy_from_slice(&c);
                    } else {
                        o.copy_from_slice(s);
                    }
                }
            }
        });
    }
    let p = pl(cx);
    release(p, tmp);
    let s = st(cx);
    s.bitmaps.owners.remove(&tmp);
    s.bitmaps.free.push(tmp);
    if let Some(o) = held.obj() {
        cx.avm.heap.get_mut(o).native = NativeData::Bitmap(0);
    }
    U
}

fn hit_test(cx: &mut Cx, t: &Value, a: &[Value]) -> Res<Value> {
    let id = me(cx, t)?;
    let first = point_arg(cx, a, 0, "firstPoint")?;
    let th = (cx.uint(a, 1, 0)?.min(255) as u8).max(1);
    let img = image(cx, id);
    let Some(other) = a.get(2) else {
        return Err(cx.null_param("secondObject"));
    };
    if let Some((x, y)) = geom::read_point(cx, other) {
        let (x, y) = (x as i32 - first.0, y as i32 - first.1);
        return Ok((inside(&img, x, y) && at(&img, x, y)[3] >= th).into());
    }
    if let Some([x, y, w, h]) = geom::read_rect(cx, other) {
        let (x, y) = (x as i32 - first.0, y as i32 - first.1);
        let r = clip([x, y, x + w as i32, y + h as i32], img.width as i32, img.height as i32);
        return Ok((r[1]..r[3]).any(|y| (r[0]..r[2]).any(|x| at(&img, x, y)[3] >= th)).into());
    }
    let b = match id_of(cx, other) {
        Some(b) => b,
        None => {
            let shown = cx.is(other, "Bitmap").then(|| cx.get_public(other, "bitmapData")).transpose()?;
            match shown.and_then(|v| id_of(cx, &v)) {
                Some(b) => b,
                None => return Err(cx.type_error(1034, "Type Coercion failed.")),
            }
        }
    };
    let second = a.get(3).and_then(|v| geom::read_point(cx, v)).unwrap_or((0.0, 0.0));
    let th2 = (cx.uint(a, 4, 1)?.min(255) as u8).max(1);
    let o = image(cx, b);
    let (dx, dy) = (second.0 as i32 - first.0, second.1 as i32 - first.1);
    let r = clip([dx, dy, dx + o.width as i32, dy + o.height as i32], img.width as i32, img.height as i32);
    Ok((r[1]..r[3])
        .any(|y| (r[0]..r[2]).any(|x| at(&img, x, y)[3] >= th && at(&o, x - dx, y - dy)[3] >= th2))
        .into())
}

/// Reads a rectangle's pixels as ARGB, for getPixels and getVector.
fn read_rect(cx: &mut Cx, id: CharacterId, r: [i32; 4]) -> Vec<u32> {
    let img = image(cx, id);
    let r = clip(r, img.width as i32, img.height as i32);
    let mut v = Vec::with_capacity(((r[2] - r[0]).max(0) * (r[3] - r[1]).max(0)) as usize);
    for y in r[1]..r[3] {
        for x in r[0]..r[2] {
            v.push(argb_straight(&at(&img, x, y)));
        }
    }
    v
}

fn write_rect(cx: &mut Cx, id: CharacterId, r: [i32; 4], v: &[u32]) {
    let opaque = !transparent(cx, id);
    edit(cx, id, |d| {
        let mut i = v.iter();
        for y in r[1]..r[3] {
            for x in r[0]..r[2] {
                let Some(c) = i.next() else {
                    return;
                };
                if inside(d, x, y) {
                    put(d, x, y, argb_premultiplied(if opaque { c | 0xFF00_0000 } else { *c }));
                }
            }
        }
    });
}

struct Rng(u64);

impl Rng {
    fn next(&mut self, lo: u32, hi: u32) -> u32 {
        self.0 = self.0 * 16807 % 2147483647;
        lo + (self.0 % (hi.saturating_sub(lo) as u64 + 1)) as u32
    }
}

pub const PACK: Pack = Pack {
    decls: "",
    fns: &[
        ("BitmapData", construct),
        ("BitmapData.width", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(size(cx, id).0.into())
        }),
        ("BitmapData.height", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(size(cx, id).1.into())
        }),
        ("BitmapData.rect", |cx, t, _| {
            let id = me(cx, t)?;
            let (w, h) = size(cx, id);
            geom::rect(cx, 0.0, 0.0, w as f64, h as f64)
        }),
        ("BitmapData.transparent", |cx, t, _| {
            let id = me(cx, t)?;
            Ok(transparent(cx, id).into())
        }),
        ("BitmapData.lock", |_, _, _| U),
        ("BitmapData.unlock", |_, _, _| U),
        ("BitmapData.getPixel", |cx, t, a| {
            let id = me(cx, t)?;
            let (x, y) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?);
            let i = image(cx, id);
            Ok(Value::Uint(if inside(&i, x, y) { argb_straight(&at(&i, x, y)) & 0xFF_FFFF } else { 0 }))
        }),
        ("BitmapData.getPixel32", |cx, t, a| {
            let id = me(cx, t)?;
            let (x, y) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?);
            let i = image(cx, id);
            Ok(Value::Uint(if inside(&i, x, y) { argb_straight(&at(&i, x, y)) } else { 0 }))
        }),
        ("BitmapData.setPixel", |cx, t, a| {
            let id = me(cx, t)?;
            let (x, y, c) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?, cx.uint(a, 2, 0)?);
            edit(cx, id, |i| {
                if inside(i, x, y) {
                    let al = at(i, x, y)[3] as u32;
                    put(i, x, y, argb_premultiplied(al << 24 | c & 0xFF_FFFF));
                }
            });
            U
        }),
        ("BitmapData.setPixel32", |cx, t, a| {
            let id = me(cx, t)?;
            let (x, y, c) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?, cx.uint(a, 2, 0)?);
            let c = if transparent(cx, id) { c } else { c | 0xFF00_0000 };
            edit(cx, id, |i| {
                if inside(i, x, y) {
                    put(i, x, y, argb_premultiplied(c));
                }
            });
            U
        }),
        ("BitmapData.getPixels", |cx, t, a| {
            let id = me(cx, t)?;
            let r = rect_arg(cx, a, 0, "rect")?;
            let v = read_rect(cx, id, r);
            Ok(byte_array::make(cx, v.iter().flat_map(|c| c.to_be_bytes()).collect()))
        }),
        ("BitmapData.copyPixelsToByteArray", |cx, t, a| {
            let id = me(cx, t)?;
            let r = rect_arg(cx, a, 0, "rect")?;
            let v = read_rect(cx, id, r);
            if let Some(b) = a.get(1) {
                let d: Vec<u8> = v.iter().flat_map(|c| c.to_be_bytes()).collect();
                byte_array::ba(cx, b)?.write(&d);
            }
            U
        }),
        ("BitmapData.setPixels", |cx, t, a| {
            let id = me(cx, t)?;
            let r = rect_arg(cx, a, 0, "rect")?;
            let Some(b @ Value::Obj(_)) = a.get(1) else {
                return Err(cx.null_param("inputByteArray"));
            };
            let n = ((r[2] - r[0]).max(0) as usize) * ((r[3] - r[1]).max(0) as usize);
            let ba = byte_array::ba(cx, b)?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                match ba.read_be::<4>() {
                    Some(c) => v.push(u32::from_be_bytes(c)),
                    None => {
                        write_rect(cx, id, r, &v);
                        return Err(byte_array::eof(cx));
                    }
                }
            }
            write_rect(cx, id, r, &v);
            U
        }),
        ("BitmapData.getVector", |cx, t, a| {
            let id = me(cx, t)?;
            let r = rect_arg(cx, a, 0, "rect")?;
            let v = read_rect(cx, id, r);
            Ok(cx.avm.new_vector(Ty::Uint, v.into_iter().map(Value::Uint).collect()))
        }),
        ("BitmapData.setVector", |cx, t, a| {
            let id = me(cx, t)?;
            let r = rect_arg(cx, a, 0, "rect")?;
            let v = match a.get(1).and_then(|v| v.obj()).map(|o| &cx.avm.heap.get(o).native) {
                Some(NativeData::VecUint(v)) => v.v.clone(),
                _ => return Err(cx.null_param("inputVector")),
            };
            write_rect(cx, id, r, &v);
            U
        }),
        ("BitmapData.fillRect", |cx, t, a| {
            let id = me(cx, t)?;
            let r = rect_arg(cx, a, 0, "rect")?;
            let c = cx.uint(a, 1, 0)?;
            let c = argb_premultiplied(if transparent(cx, id) { c } else { c | 0xFF00_0000 });
            let (w, h) = size(cx, id);
            let r = clip(r, w, h);
            if pl(cx).gpu_edit(id, r, BitmapOp::Fill(c)) {
                return U;
            }
            edit(cx, id, |i| {
                for y in r[1]..r[3] {
                    let o = (y as usize * w as usize + r[0] as usize) * 4;
                    let n = (r[2] - r[0]).max(0) as usize * 4;
                    for p in i.premultiplied[o..o + n].chunks_exact_mut(4) {
                        p.copy_from_slice(&c);
                    }
                }
            });
            U
        }),
        ("BitmapData.floodFill", |cx, t, a| {
            let id = me(cx, t)?;
            let (x, y, c) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?, cx.uint(a, 2, 0)?);
            let c = argb_premultiplied(if transparent(cx, id) { c } else { c | 0xFF00_0000 });
            edit(cx, id, |i| {
                if !inside(i, x, y) || at(i, x, y) == c {
                    return;
                }
                let old = at(i, x, y);
                let mut work = vec![(x, y)];
                while let Some((x, y)) = work.pop() {
                    if inside(i, x, y) && at(i, x, y) == old {
                        put(i, x, y, c);
                        work.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]);
                    }
                }
            });
            U
        }),
        ("BitmapData.copyPixels", copy_pixels),
        ("BitmapData.copyChannel", |cx, t, a| {
            let id = me(cx, t)?;
            let src = data_arg(cx, a, 0, "sourceBitmapData")?;
            let r = rect_arg(cx, a, 1, "sourceRect")?;
            let to = point_arg(cx, a, 2, "destPoint")?;
            let shift = |c: u32| match c {
                1 => Some(16),
                2 => Some(8),
                4 => Some(0),
                8 => Some(24),
                _ => None,
            };
            let (sc, dc) = (shift(cx.uint(a, 3, 0)?), shift(cx.uint(a, 4, 0)?));
            let opaque = !transparent(cx, id);
            let s = image(cx, src);
            let (q, (dx, dy)) = overlap(r, (s.width as i32, s.height as i32), to, size(cx, id));
            edit(cx, id, |d| {
                for y in q[1]..q[3] {
                    for x in q[0]..q[2] {
                        let v = sc.map_or(0, |s_| argb_straight(&at(&s, x, y)) >> s_ & 0xff);
                        if let Some(k) = dc {
                            let o = argb_straight(&at(d, x + dx, y + dy)) & !(0xff << k) | v << k;
                            put(d, x + dx, y + dy, argb_premultiplied(if opaque { o | 0xFF00_0000 } else { o }));
                        }
                    }
                }
            });
            U
        }),
        ("BitmapData.colorTransform", |cx, t, a| {
            let id = me(cx, t)?;
            let r = rect_arg(cx, a, 0, "rect")?;
            let Some(c) = a.get(1).and_then(|v| geom::read_cxform(cx, v)) else {
                return Err(cx.null_param("colorTransform"));
            };
            let opaque = !transparent(cx, id);
            let (w, h) = size(cx, id);
            let r = clip(r, w, h);
            let mut color = color_transform(c);
            if opaque {
                color.mult[3] = 1.;
                color.add[3] = 0.;
            }
            if pl(cx).gpu_blit(id, id, r, Matrix::IDENTITY, color, false, None) {
                return U;
            }
            edit(cx, id, |i| {
                for y in r[1]..r[3] {
                    for x in r[0]..r[2] {
                        let v = transform(argb_straight(&at(i, x, y)), &c);
                        put(i, x, y, argb_premultiplied(if opaque { v | 0xFF00_0000 } else { v }));
                    }
                }
            });
            U
        }),
        ("BitmapData.getColorBoundsRect", |cx, t, a| {
            let id = me(cx, t)?;
            let (mask, color) = (cx.uint(a, 0, 0)?, cx.uint(a, 1, 0)?);
            let find = cx.boolean(a, 2, true);
            let i = image(cx, id);
            let mut b = [i32::MAX, i32::MAX, 0, 0];
            for y in 0..i.height as i32 {
                for x in 0..i.width as i32 {
                    if (argb_straight(&at(&i, x, y)) & mask == color) == find {
                        b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
                    }
                }
            }
            if b[0] == i32::MAX {
                b = [0; 4];
            }
            geom::rect(cx, b[0] as f64, b[1] as f64, (b[2] - b[0]) as f64, (b[3] - b[1]) as f64)
        }),
        ("BitmapData.scroll", |cx, t, a| {
            let id = me(cx, t)?;
            let (dx, dy) = (cx.int(a, 0, 0)?, cx.int(a, 1, 0)?);
            let s = image(cx, id);
            let (w, h) = (s.width as i32, s.height as i32);
            let (q, (dx, dy)) = overlap([0, 0, w, h], (w, h), (dx, dy), (w, h));
            edit(cx, id, |d| {
                for y in q[1]..q[3] {
                    for x in q[0]..q[2] {
                        put(d, x + dx, y + dy, at(&s, x, y));
                    }
                }
            });
            U
        }),
        ("BitmapData.hitTest", hit_test),
        ("BitmapData.draw", draw),
        ("BitmapData.drawWithQuality", draw),
        ("BitmapData.applyFilter", apply_filter),
        ("BitmapData.generateFilterRect", |cx, t, a| {
            me(cx, t)?;
            let r = rect_arg(cx, a, 0, "sourceRect")?;
            let f = match a.get(1) {
                Some(v) => geom::filter_of(cx, v)?,
                None => None,
            };
            let (px, py) = f.map_or((0.0, 0.0), |f| crate::filter_padding(&[f]));
            let (px, py) = (px.ceil() as f64, py.ceil() as f64);
            geom::rect(cx, r[0] as f64 - px, r[1] as f64 - py, (r[2] - r[0]) as f64 + 2.0 * px, (r[3] - r[1]) as f64 + 2.0 * py)
        }),
        ("BitmapData.dispose", |cx, t, _| {
            let (Some(id), Some(o)) = (id_of(cx, t), t.obj()) else {
                return U;
            };
            cx.avm.heap.get_mut(o).native = NativeData::Bitmap(0);
            release(pl(cx), id);
            // The number is free once nothing that showed it is left; the
            // collector sees to that.
            U
        }),
        ("BitmapData.clone", |cx, t, _| {
            let id = me(cx, t)?;
            let (i, tr) = (image(cx, id), transparent(cx, id));
            let c = cx.avm.native_class("BitmapData");
            let o = cx.allocate(c)?;
            attach(cx, &o, i, tr)?;
            Ok(o)
        }),
        ("BitmapData.noise", |cx, t, a| {
            let id = me(cx, t)?;
            let seed = cx.int(a, 0, 0)? as i64;
            let (lo, hi) = (cx.uint(a, 1, 0)?.min(255), cx.uint(a, 2, 255)?.min(255));
            let ch = cx.uint(a, 3, 7)?;
            let gray = cx.boolean(a, 4, false);
            let tr = transparent(cx, id);
            let mut r = Rng(if seed <= 0 { 1 - seed } else { seed } as u64);
            edit(cx, id, |i| {
                for p in i.premultiplied.chunks_exact_mut(4) {
                    let mut c = [0u32; 4];
                    if gray {
                        c = [r.next(lo, hi); 4];
                    } else {
                        for (k, v) in c.iter_mut().enumerate().take(3) {
                            if ch & 1 << k != 0 {
                                *v = r.next(lo, hi);
                            }
                        }
                    }
                    c[3] = if tr && ch & 8 != 0 { r.next(lo, hi) } else { 255 };
                    p.copy_from_slice(&argb_premultiplied(c[3] << 24 | c[0] << 16 | c[1] << 8 | c[2]));
                }
            });
            U
        }),
        ("BitmapData.perlinNoise", |cx, t, a| {
            let id = me(cx, t)?;
            let (bx, by) = (cx.num(a, 0, 0.0)?, cx.num(a, 1, 0.0)?);
            let octaves = cx.uint(a, 2, 0)?.min(64) as usize;
            let seed = cx.int(a, 3, 0)? as i64;
            let (stitch, fractal) = (cx.boolean(a, 4, false), cx.boolean(a, 5, false));
            let ch = cx.uint(a, 6, 7)?;
            let gray = cx.boolean(a, 7, false);
            let l = a.get(8).map(|v| flint_avm2::builtins::array::items(cx, v)).unwrap_or_default();
            let mut off: Vec<(f64, f64)> = l.iter().map(|v| geom::read_point(cx, v).unwrap_or((0.0, 0.0))).collect();
            off.resize(octaves, (0.0, 0.0));
            let tr = transparent(cx, id);
            let n = super::noise::Noise::new(seed);
            let inv = |v: f64| if v == 0.0 { 0.0 } else { 1.0 / v };
            let freq = (inv(bx), inv(by));
            edit(cx, id, |i| {
                let (w, h) = (i.width, i.height);
                let st = stitch.then_some((w as f64, h as f64));
                for y in 0..h {
                    for x in 0..w {
                        let f = |c: usize| n.turbulence(c, (x as f64, y as f64), freq, fractal, st, &off);
                        let mut v = [-1.0, -1.0, -1.0, 1.0];
                        if gray {
                            let g = f(0);
                            v = [g, g, g, if ch & 8 != 0 { f(1) } else { 1.0 }];
                        } else {
                            // Channels left out do not use up a noise.
                            let mut c = 0;
                            for (k, v) in v.iter_mut().enumerate() {
                                if ch & 1 << k != 0 {
                                    *v = f(c);
                                    c += 1;
                                }
                            }
                        }
                        let b = v.map(|v| (if fractal { (v * 255.0 + 255.0 + 0.5) / 2.0 } else { v * 255.0 + 0.5 }) as u8 as u32);
                        let al = if tr { b[3] } else { 255 };
                        put(i, x as i32, y as i32, argb_premultiplied(al << 24 | b[0] << 16 | b[1] << 8 | b[2]));
                    }
                }
            });
            U
        }),
        ("BitmapData.threshold", |cx, t, a| {
            let id = me(cx, t)?;
            let src = data_arg(cx, a, 0, "sourceBitmapData")?;
            let r = rect_arg(cx, a, 1, "sourceRect")?;
            let to = point_arg(cx, a, 2, "destPoint")?;
            let op = cx.string(a, 3, "")?.to_string();
            let th = cx.uint(a, 4, 0)?;
            let opaque = !transparent(cx, id);
            let color = argb_premultiplied(cx.uint(a, 5, 0)? | if opaque { 0xff00_0000 } else { 0 });
            let mask = cx.uint(a, 6, 0xFFFF_FFFF)?;
            let copy = cx.boolean(a, 7, false);
            let op = match op.as_str() {
                "<" => Comparison::Less,
                "<=" => Comparison::LessEqual,
                ">" => Comparison::Greater,
                ">=" => Comparison::GreaterEqual,
                "==" => Comparison::Equal,
                "!=" => Comparison::NotEqual,
                _ => return Err(cx.arg_error(2008, "Parameter operation must be one of the accepted values.")),
            };
            let (q, (dx, dy)) = overlap(r, size(cx, src), to, size(cx, id));
            if q[0] >= q[2] || q[1] >= q[3] {
                return Ok(Value::Uint(0));
            }
            let p = pl(cx);
            if let (Some(source), Some(dest)) = (p.texture(src), p.texture(id)) {
                let how = Threshold { source, rect: q, offset: (dx, dy), op, threshold: th, mask, color, copy, opaque };
                if let Some(n) = p.backend.as_mut().and_then(|b| b.threshold_bitmap(dest, how)) {
                    p.bitmap_written(id);
                    return Ok(Value::Uint(n));
                }
            }
            let test = |v: u32| {
                let (v, t) = (v & mask, th & mask);
                match op {
                    Comparison::Less => v < t,
                    Comparison::LessEqual => v <= t,
                    Comparison::Greater => v > t,
                    Comparison::GreaterEqual => v >= t,
                    Comparison::Equal => v == t,
                    Comparison::NotEqual => v != t,
                }
            };
            let s = image(cx, src);
            let mut n = 0;
            edit(cx, id, |d| {
                for y in q[1]..q[3] {
                    for x in q[0]..q[2] {
                        let c = at(&s, x, y);
                        if test(argb_straight(&c)) {
                            n += 1;
                            put(d, x + dx, y + dy, color);
                        } else if copy {
                            let c = if opaque { argb_premultiplied(argb_straight(&c) | 0xff00_0000) } else { c };
                            put(d, x + dx, y + dy, c);
                        }
                    }
                }
            });
            Ok(Value::Uint(n))
        }),
        ("BitmapData.paletteMap", |cx, t, a| {
            let id = me(cx, t)?;
            let src = data_arg(cx, a, 0, "sourceBitmapData")?;
            let r = rect_arg(cx, a, 1, "sourceRect")?;
            let to = point_arg(cx, a, 2, "destPoint")?;
            let map: Vec<Option<Vec<u32>>> = (3..7)
                .map(|i| {
                    let v = a.get(i).filter(|v| !v.is_nullish())?;
                    Some(flint_avm2::builtins::array::items(cx, v).iter().map(|v| flint_avm2::value::to_u32(v.prim_number())).collect())
                })
                .collect();
            let s = image(cx, src);
            let opaque = !transparent(cx, id);
            let (q, (dx, dy)) = overlap(r, (s.width as i32, s.height as i32), to, size(cx, id));
            edit(cx, id, |d| {
                for y in q[1]..q[3] {
                    for x in q[0]..q[2] {
                        let c = argb_straight(&at(&s, x, y));
                        let mut o = 0u32;
                        for (k, sh) in [16, 8, 0, 24].into_iter().enumerate() {
                            let v = c >> sh & 0xff;
                            o = o.wrapping_add(match &map[k] {
                                Some(m) => m.get(v as usize).copied().unwrap_or(0),
                                None => v << sh,
                            });
                        }
                        put(d, x + dx, y + dy, argb_premultiplied(if opaque { o | 0xFF00_0000 } else { o }));
                    }
                }
            });
            U
        }),
        ("BitmapData.compare", |cx, t, a| {
            let id = me(cx, t)?;
            let o = data_arg(cx, a, 0, "otherBitmapData")?;
            let (p, q) = (image(cx, id), image(cx, o));
            if p.width != q.width {
                return Ok((-3).into());
            }
            if p.height != q.height {
                return Ok((-4).into());
            }
            if p.premultiplied == q.premultiplied {
                return Ok(0.into());
            }
            let mut out = Vec::with_capacity(p.premultiplied.len());
            for (x, y) in p.premultiplied.chunks_exact(4).zip(q.premultiplied.chunks_exact(4)) {
                let (x, y) = (argb_straight(x), argb_straight(y));
                let d = |s: u32| (x >> s & 0xff).wrapping_sub(y >> s & 0xff) & 0xff;
                out.extend(argb_premultiplied(if x == y {
                    0
                } else if x & 0xFF_FFFF != y & 0xFF_FFFF {
                    0xFF00_0000 | d(16) << 16 | d(8) << 8 | d(0)
                } else {
                    d(24) * 0x0101_0101
                }));
            }
            new_data(cx, Rgba8Image { width: p.width, height: p.height, premultiplied: out }, true)
        }),
        ("BitmapData.merge", |cx, t, a| {
            let id = me(cx, t)?;
            let src = data_arg(cx, a, 0, "sourceBitmapData")?;
            let r = rect_arg(cx, a, 1, "sourceRect")?;
            let to = point_arg(cx, a, 2, "destPoint")?;
            let m = [cx.uint(a, 3, 0)?, cx.uint(a, 4, 0)?, cx.uint(a, 5, 0)?, cx.uint(a, 6, 0)?].map(|v| v.min(256));
            let opaque = !transparent(cx, id);
            let s = image(cx, src);
            let (q, (dx, dy)) = overlap(r, (s.width as i32, s.height as i32), to, size(cx, id));
            edit(cx, id, |d| {
                for y in q[1]..q[3] {
                    for x in q[0]..q[2] {
                        let (c, o) = (argb_straight(&at(&s, x, y)), argb_straight(&at(d, x + dx, y + dy)));
                        let mut v = 0;
                        for (k, sh) in [16, 8, 0, 24].into_iter().enumerate() {
                            v |= ((c >> sh & 0xff) * m[k] + (o >> sh & 0xff) * (256 - m[k])) / 256 << sh;
                        }
                        put(d, x + dx, y + dy, argb_premultiplied(if opaque { v | 0xFF00_0000 } else { v }));
                    }
                }
            });
            U
        }),
        ("BitmapData.histogram", |cx, t, a| {
            let id = me(cx, t)?;
            let r = match a.first().filter(|v| !v.is_nullish()) {
                Some(_) => rect_arg(cx, a, 0, "hRect")?,
                None => [0, 0, i32::MAX, i32::MAX],
            };
            let mut n = vec![vec![0.0f64; 256]; 4];
            for c in read_rect(cx, id, r) {
                for (k, sh) in [16, 8, 0, 24].into_iter().enumerate() {
                    n[k][(c >> sh & 0xff) as usize] += 1.0;
                }
            }
            let l: Vec<Value> = n.into_iter().map(|v| cx.avm.new_vector(Ty::Number, v.into_iter().map(Value::Number).collect())).collect();
            Ok(cx.avm.new_array(l))
        }),
    ],
    allocs: &[],
};

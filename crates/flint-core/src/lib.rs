//! Flint core: the character library, the display tree and the frame loop.
//! It never touches the browser; each frame it emits a `CommandList` that a
//! `RenderBackend` draws.

pub mod bitmap;
pub mod bounds;
pub mod display;
pub mod geom;
pub mod library;
pub mod morph;
pub mod render;
pub mod sheet;
pub mod timeline;

use std::collections::HashMap;
use std::rc::Rc;

use flint_swf::{Header, Rgb, StreamDecoder, SwfError, Tag, TagRecord, parse_tag, tag_name, tag_records};

pub use bitmap::{ImageDecoder, NullImageDecoder, Rgba8Image};
use display::{ClipState, DisplayTree, Node, NodeId, NodeKind};
use geom::{Bounds, ColorTransform, Matrix};
use library::{Character, CharacterId, Library, ShapeDef, SpriteDef};
use render::{BitmapHandle, BitmapInfo, BitmapLookup, Command, CommandList, RenderBackend, ShapeHandle, Viewport};
use timeline::{Depth, PlaceState, Placement, Timeline};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    Low,
    Medium,
    #[default]
    High,
}

impl Quality {
    pub fn from_u8(q: u8) -> Quality {
        match q {
            0 => Quality::Low,
            1 => Quality::Medium,
            _ => Quality::High,
        }
    }
}

pub struct PlayerConfig {
    pub image_decoder: Box<dyn ImageDecoder>,
    pub quality: Quality,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        PlayerConfig { image_decoder: Box::new(NullImageDecoder), quality: Quality::High }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub frame: u16,
    pub nodes: usize,
    pub draw_commands: usize,
}

/// How long a frame may wait for its images before it is drawn without them.
pub const IMAGE_WAIT_MS: f64 = 500.0;
/// Most frames one `tick` call runs.
pub const MAX_FRAMES_PER_TICK: u32 = 4;
/// Deepest sprite nesting instantiated (guards against self-containing
/// sprites).
const MAX_NESTING: u32 = 64;

pub struct Player {
    config: PlayerConfig,
    decoder: StreamDecoder,
    header: Option<Header>,
    library: Library,
    root: SpriteDef,
    /// The End tag of the root has been read.
    complete: bool,
    tree: DisplayTree,
    background: Rgb,
    acc_ms: f64,
    wait_ms: f64,
    started: bool,
    pending_images: Vec<CharacterId>,
    /// DoInitAction blocks (sprite id, actions), for plan 3.
    pub init_actions: Vec<(CharacterId, library::ActionRef)>,
    backend: Option<Box<dyn RenderBackend>>,
    shapes: HashMap<ShapeKey, ShapeReg>,
    bitmap_handles: HashMap<CharacterId, BitmapHandle>,
    list: CommandList,
    /// Bumped whenever an image arrives, so cached layers redraw.
    image_epoch: u32,
}

/// What a registered shape was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShapeKey {
    Shape(CharacterId),
    Morph(CharacterId, u16),
    Glyph(CharacterId, u16),
    /// A shape the player made itself (library sheets).
    Own(u32),
}

#[derive(Debug, Clone, Copy)]
struct ShapeReg {
    handle: ShapeHandle,
    /// Registered while some of its bitmaps were still decoding.
    provisional: bool,
}

struct Lookup<'a> {
    lib: &'a Library,
    handles: &'a HashMap<CharacterId, BitmapHandle>,
}

impl BitmapLookup for Lookup<'_> {
    fn bitmap(&self, id: CharacterId) -> Option<BitmapInfo> {
        let handle = *self.handles.get(&id)?;
        let b = self.lib.bitmap(id)?;
        Some(BitmapInfo { handle, width: b.width.get(), height: b.height.get() })
    }
}

impl Player {
    pub fn new(config: PlayerConfig) -> Player {
        let root = Node::new(NodeKind::Clip(ClipState { sprite: 0, frame: 0, playing: true }), 0);
        Player {
            config,
            decoder: StreamDecoder::new(),
            header: None,
            library: Library::default(),
            root: SpriteDef { timeline: Timeline::new(), ..SpriteDef::default() },
            complete: false,
            tree: DisplayTree::new(root),
            background: Rgb { r: 255, g: 255, b: 255 },
            acc_ms: 0.0,
            wait_ms: 0.0,
            started: false,
            pending_images: Vec::new(),
            init_actions: Vec::new(),
            backend: None,
            shapes: HashMap::new(),
            bitmap_handles: HashMap::new(),
            list: CommandList::default(),
            image_epoch: 0,
        }
    }

    /// The backend shapes and bitmaps register with as they are first drawn.
    pub fn attach_backend(&mut self, backend: Box<dyn RenderBackend>) {
        self.backend = Some(backend);
        self.shapes.clear();
        self.bitmap_handles.clear();
    }

    pub fn backend_mut(&mut self) -> Option<&mut (dyn RenderBackend + 'static)> {
        self.backend.as_deref_mut()
    }

    /// Draws the last `render`ed list with the attached backend.
    pub fn submit(&mut self) {
        if let Some(b) = self.backend.as_mut() {
            b.submit(&self.list);
        }
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32) {
        if let Some(b) = self.backend.as_mut() {
            b.resize(width_px, height_px);
        }
    }

    /// Feeds the next chunk of the SWF file. Tags parse as they complete.
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Result<(), SwfError> {
        self.decoder.push(chunk)?;
        self.drain_tags();
        Ok(())
    }

    /// Call once the whole file has been pushed.
    pub fn finish_bytes(&mut self) -> Result<(), SwfError> {
        let r = self.decoder.finish();
        self.drain_tags();
        r
    }

    pub fn header(&self) -> Option<&Header> {
        self.header.as_ref()
    }

    pub fn bytes_in(&self) -> usize {
        self.decoder.bytes_in()
    }

    pub fn frames_loaded(&self) -> u16 {
        self.root.timeline.frames_loaded()
    }

    pub fn is_complete(&self) -> bool {
        self.complete
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    pub fn tree(&self) -> &DisplayTree {
        &self.tree
    }

    pub fn background(&self) -> Rgb {
        self.background
    }

    pub fn root_timeline(&self) -> &SpriteDef {
        &self.root
    }

    pub fn quality(&self) -> Quality {
        self.config.quality
    }

    pub fn set_quality(&mut self, q: Quality) {
        self.config.quality = q;
        if let Some(b) = self.backend.as_mut() {
            b.set_quality(q);
        }
    }

    /// The root's current frame (0 before the first).
    pub fn frame(&self) -> u16 {
        match self.tree.get(self.tree.root()).map(|n| n.kind) {
            Some(NodeKind::Clip(s)) => s.frame,
            _ => 0,
        }
    }

    /// The first frame has been put on the display list.
    pub fn started(&self) -> bool {
        self.started
    }

    fn version(&self) -> u8 {
        self.header.as_ref().map(|h| h.version).unwrap_or(10)
    }

    fn drain_tags(&mut self) {
        if self.header.is_none() {
            self.header = self.decoder.header().cloned();
            if let Some(h) = &self.header {
                self.root.frame_count = h.frame_count;
            }
        }
        while let Some(rec) = self.decoder.next_tag() {
            self.root_tag(rec);
        }
    }

    fn root_tag(&mut self, rec: TagRecord) {
        let version = self.version();
        let tag = match parse_tag(&rec, version) {
            Ok((t, _)) => t,
            Err(e) => {
                self.library.errors.push(format!("{} at {}: {e}", tag_name(rec.code), rec.offset));
                return;
            }
        };
        match &tag {
            Tag::End => self.complete = true,
            Tag::SetBackgroundColor(c) => self.background = *c,
            Tag::DoInitAction { sprite_id, actions } => {
                let r = self.library.add_actions(actions);
                self.init_actions.push((*sprite_id, r));
            }
            Tag::DefineSprite { id, frame_count, tags } => {
                let sprite = build_sprite(&mut self.library, *id, *frame_count, tags, rec.offset, version);
                self.library.insert(*id, Character::Sprite(Rc::new(sprite)));
            }
            _ => frame_tag(&mut self.library, &mut self.root, &tag, version),
        }
    }

    fn poll_images(&mut self) {
        for (id, img) in self.config.image_decoder.poll() {
            self.image_epoch = self.image_epoch.wrapping_add(1);
            if let Some(b) = self.library.bitmap(id) {
                let mut img = img;
                if img.premultiplied.len() != (img.width * img.height * 4) as usize {
                    img = Rgba8Image { width: 0, height: 0, premultiplied: Vec::new() };
                }
                b.deliver(img);
            }
        }
        let lib = &self.library;
        self.pending_images.retain(|id| matches!(lib.bitmap(*id).map(|b| b.state()), Some(bitmap::BitmapState::Pending)));
        if self.pending_images.is_empty() {
            self.wait_ms = 0.0;
        }
    }

    fn ctx(&mut self) -> Ctx<'_> {
        Ctx {
            tree: &mut self.tree,
            lib: &self.library,
            root_tl: &self.root.timeline,
            root_frames: if self.complete {
                self.root.timeline.frames_loaded().max(1)
            } else {
                self.root.timeline.frames_loaded()
            },
            root_complete: self.complete,
            decoder: self.config.image_decoder.as_mut(),
            pending: &mut self.pending_images,
            nesting: 0,
        }
    }

    /// Advances whole frames at the movie's frame rate, at most
    /// `MAX_FRAMES_PER_TICK` per call. The first frame goes on the display
    /// list as soon as its tags are in. A frame whose images are still
    /// decoding holds the timeline for up to `IMAGE_WAIT_MS`.
    pub fn tick(&mut self, dt_ms: f64) {
        self.poll_images();
        if !self.started {
            if self.frames_loaded() >= 1 {
                let root = self.tree.root();
                self.ctx().goto_frame(root, 1, false);
                self.started = true;
                self.acc_ms = 0.0;
            }
            return;
        }
        let fps = self.header.as_ref().map(|h| h.frame_rate).unwrap_or(24.0);
        let fps = if fps.is_finite() && fps >= 0.01 { fps } else { 12.0 };
        let frame_ms = 1000.0 / fps as f64;
        self.acc_ms += dt_ms.max(0.0);
        if !self.pending_images.is_empty() {
            self.wait_ms += dt_ms.max(0.0);
            if self.wait_ms < IMAGE_WAIT_MS {
                self.acc_ms = self.acc_ms.min(frame_ms);
                return;
            }
            self.pending_images.clear();
            self.wait_ms = 0.0;
        }
        let mut n = 0;
        while self.acc_ms >= frame_ms && n < MAX_FRAMES_PER_TICK {
            self.acc_ms -= frame_ms;
            self.step();
            n += 1;
            if !self.pending_images.is_empty() {
                break;
            }
        }
        if n == MAX_FRAMES_PER_TICK {
            self.acc_ms = self.acc_ms.min(frame_ms);
        }
    }

    /// Runs exactly one frame (the dev viewer's step).
    pub fn step(&mut self) {
        if !self.started {
            self.tick(0.0);
            return;
        }
        let root = self.tree.root();
        self.ctx().run_clip(root);
    }

    pub fn stats(&self) -> Stats {
        let draws = self
            .list
            .commands
            .iter()
            .filter(|c| matches!(c, Command::DrawShape { .. } | Command::DrawBitmap { .. }))
            .count();
        Stats { frame: self.frame(), nodes: self.tree.len(), draw_commands: draws }
    }

    /// Stage twips to device pixels for the viewport: Flash's `showAll`
    /// (fit, keep the aspect ratio, centre).
    pub fn view_matrix(&self, vp: &Viewport) -> Matrix {
        let stage = self
            .header
            .as_ref()
            .map(|h| Bounds::from_swf(&h.stage))
            .filter(|b| b.width() > 0.0 && b.height() > 0.0)
            .unwrap_or(Bounds::new(0.0, 0.0, 550.0 * 20.0, 400.0 * 20.0));
        let (sw, sh) = (stage.width() / 20.0, stage.height() / 20.0);
        let scale = (vp.width_px as f32 / sw).min(vp.height_px as f32 / sh);
        let ox = (vp.width_px as f32 - sw * scale) / 2.0;
        let oy = (vp.height_px as f32 - sh * scale) / 2.0;
        Matrix { a: scale / 20.0, b: 0.0, c: 0.0, d: scale / 20.0, tx: ox - stage.x0 * scale / 20.0, ty: oy - stage.y0 * scale / 20.0 }
    }

    /// Builds this frame's command list. Shapes and bitmaps register with
    /// the attached backend the first time they are drawn.
    pub fn render(&mut self, viewport: Viewport) -> &CommandList {
        let view = self.view_matrix(&viewport);
        let stage = self.header.as_ref().map(|h| Bounds::from_swf(&h.stage)).unwrap_or_default();
        self.list.commands.clear();
        self.list.background = self.background;
        self.list.viewport = viewport;
        self.list.stage = stage.transform(&view);
        if self.started {
            let root = self.tree.root();
            let mut d = Drawer { p: self, view_scale: view.a * 20.0 };
            d.children(root, &view, &ColorTransform::IDENTITY, false);
        }
        &self.list
    }

    /// Draws one character on its own (library contact sheets): `m` maps
    /// its twips to device pixels.
    pub fn draw_character(&mut self, id: CharacterId, ratio: u16, m: &Matrix, cx: &ColorTransform) {
        let mut d = Drawer { p: self, view_scale: 1.0 };
        d.character(id, ratio, m, cx);
    }

    /// Draws a shape that is not in the library (contact sheet masks),
    /// registered once under `key`.
    pub fn draw_own_shape(&mut self, key: ShapeKey, def: &Rc<ShapeDef>, m: &Matrix) {
        let mut d = Drawer { p: self, view_scale: 1.0 };
        d.shape(key, def, m, &ColorTransform::IDENTITY);
    }

    /// Starts a hand-built command list (library contact sheets).
    pub fn begin_list(&mut self, viewport: Viewport, background: Rgb) {
        self.list.commands.clear();
        self.list.background = background;
        self.list.viewport = viewport;
        self.list.stage = Bounds::new(0.0, 0.0, viewport.width_px as f32, viewport.height_px as f32);
    }

    pub fn push_command(&mut self, c: Command) {
        self.list.commands.push(c);
    }

    pub fn list(&self) -> &CommandList {
        &self.list
    }

    /// Requests every image of the library (contact sheets); true when all
    /// have arrived or failed.
    pub fn request_all_images(&mut self) -> bool {
        self.poll_images();
        let mut done = true;
        let ids: Vec<CharacterId> = self.library.ids().collect();
        for id in ids {
            if let Some(b) = self.library.bitmap(id) {
                if !b.request(self.config.image_decoder.as_mut()) {
                    done = false;
                }
            }
        }
        done
    }
}

/// The render traversal: depth order, matrices and colour transforms
/// multiplied down the tree, masks through the stencil, layers for filters,
/// blend modes and cacheAsBitmap.
struct Drawer<'a> {
    p: &'a mut Player,
    /// Device pixels per stage pixel, for filter sizes.
    view_scale: f32,
}

impl Drawer<'_> {
    fn emit(&mut self, c: Command) {
        self.p.list.commands.push(c);
    }

    fn children(&mut self, parent: NodeId, m: &Matrix, cx: &ColorTransform, in_mask: bool) {
        let kids: Vec<(NodeId, i32, Option<i32>)> = match self.p.tree.get(parent) {
            Some(n) => n
                .children
                .values()
                .filter_map(|c| self.p.tree.get(*c).map(|cn| (*c, cn.depth, cn.clip_depth)))
                .collect(),
            None => return,
        };
        let mut masks: Vec<(i32, NodeId)> = Vec::new();
        for (k, depth, clip) in kids {
            while let Some(&(cd, mid)) = masks.last() {
                if depth <= cd {
                    break;
                }
                masks.pop();
                self.emit(Command::DeactivateMask);
                self.node(mid, m, cx, true);
                self.emit(Command::PopMask);
            }
            match clip {
                Some(cd) if !in_mask => {
                    self.emit(Command::PushMask);
                    self.node(k, m, cx, true);
                    self.emit(Command::ActivateMask);
                    masks.push((cd, k));
                }
                // A mask inside a mask's content is ignored.
                Some(_) => {}
                None => self.node(k, m, cx, in_mask),
            }
        }
        while let Some((_, mid)) = masks.pop() {
            self.emit(Command::DeactivateMask);
            self.node(mid, m, cx, true);
            self.emit(Command::PopMask);
        }
    }

    fn node(&mut self, id: NodeId, parent_m: &Matrix, parent_cx: &ColorTransform, in_mask: bool) {
        let Some(n) = self.p.tree.get(id) else {
            return;
        };
        if !n.visible && !in_mask {
            return;
        }
        let m = parent_m.mul(&n.matrix);
        let cx = parent_cx.mul(&n.cxform);
        let kind = n.kind;
        let ratio = n.ratio;
        let layered = !in_mask && n.needs_layer();
        let blend = n.blend;
        let mut pushed_blend = false;
        let mut pushed_layer = false;
        if layered {
            if blend != flint_swf::BlendMode::Normal {
                self.emit(Command::PushBlend(blend));
                pushed_blend = true;
            }
            let n = self.p.tree.get(id).unwrap();
            if !n.filters.is_empty() || n.cache_as_bitmap {
                let filters = scale_filters(&n.filters, self.view_scale);
                let (px, py) = filter_padding(&filters);
                let bounds = bounds::subtree_bounds(&self.p.tree, &self.p.library, id, &m).grow(px + 2.0, py + 2.0);
                let sig = (m, cx, self.p.image_epoch);
                let stale = n.dirty || n.cached != Some(sig);
                if stale {
                    self.emit(Command::DropCache(id));
                }
                if let Some(nm) = self.p.tree.get_mut(id) {
                    nm.dirty = false;
                    nm.cached = Some(sig);
                }
                self.emit(Command::PushLayer { filters, bounds, cache_key: Some(id) });
                pushed_layer = true;
            }
        }
        match kind {
            NodeKind::Clip(_) | NodeKind::Button(_) => self.children(id, &m, &cx, in_mask),
            NodeKind::EditText(_) => {}
            k => self.character(k.character(), ratio, &m, &cx),
        }
        if pushed_layer {
            self.emit(Command::PopLayer);
        }
        if pushed_blend {
            self.emit(Command::PopBlend);
        }
    }

    /// Draws a shape, morph, bitmap or static text character.
    fn character(&mut self, id: CharacterId, ratio: u16, m: &Matrix, cx: &ColorTransform) {
        match self.p.library.get(id).cloned() {
            Some(Character::Shape(s)) => self.shape(ShapeKey::Shape(id), &s, m, cx),
            Some(Character::Morph(def)) => {
                let (s, evicted) = morph::morph_at(&def, ratio);
                if let Some(r) = evicted {
                    if let Some(reg) = self.p.shapes.remove(&ShapeKey::Morph(id, r)) {
                        if let Some(b) = self.p.backend.as_mut() {
                            b.release_shape(reg.handle);
                        }
                    }
                }
                self.shape(ShapeKey::Morph(id, ratio), &s, m, cx);
            }
            Some(Character::Bitmap(_)) => {
                if let Some(h) = self.bitmap(id) {
                    self.emit(Command::DrawBitmap { bitmap: h, transform: *m, cxform: *cx, smoothed: false });
                }
            }
            Some(Character::Text(t)) => self.text(&t, m, cx),
            _ => {}
        }
    }

    fn text(&mut self, t: &library::TextDef, m: &Matrix, cx: &ColorTransform) {
        let base = m.mul(&t.matrix);
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut font: Option<Rc<library::FontDef>> = None;
        let mut color = [0u8, 0, 0, 255];
        let mut height = 240.0f32;
        for r in &t.records {
            if let Some(f) = r.font {
                font = self.p.library.font(f).cloned();
            }
            if let Some(c) = r.color {
                color = [c.r, c.g, c.b, c.a];
            }
            if let Some(v) = r.x {
                x = v as f32;
            }
            if let Some(v) = r.y {
                y = v as f32;
            }
            if let Some(h) = r.height {
                height = h as f32;
            }
            let Some(f) = font.clone() else {
                continue;
            };
            let tint = cx.mul(&ColorTransform::tint(color[0], color[1], color[2], color[3]));
            let s = height / f.em;
            for &(index, advance) in &r.glyphs {
                if let Some(g) = f.glyphs.get(index as usize) {
                    let gm = base.mul(&Matrix { a: s, b: 0.0, c: 0.0, d: s, tx: x, ty: y });
                    self.shape(ShapeKey::Glyph(f.id, index as u16), g, &gm, &tint);
                }
                x += advance as f32;
            }
        }
    }

    /// The bitmap's handle, registering it once its pixels are in.
    fn bitmap(&mut self, id: CharacterId) -> Option<BitmapHandle> {
        if let Some(h) = self.p.bitmap_handles.get(&id) {
            return Some(*h);
        }
        let b = self.p.library.bitmap(id)?.clone();
        b.request(self.p.config.image_decoder.as_mut());
        let img = b.image()?;
        let h = self.p.backend.as_mut()?.register_bitmap(&img);
        self.p.bitmap_handles.insert(id, h);
        Some(h)
    }

    fn shape(&mut self, key: ShapeKey, def: &Rc<ShapeDef>, m: &Matrix, cx: &ColorTransform) {
        if self.p.backend.is_none() {
            self.emit(Command::DrawShape { shape: ShapeHandle(0), bucket: 0, transform: *m, cxform: *cx });
            return;
        }
        // Bitmaps first: a shape registered before its bitmaps arrive is
        // provisional and registered again once they have.
        let mut ready = true;
        for dep in def.bitmap_deps.iter() {
            if self.bitmap(*dep).is_none() {
                if let Some(b) = self.p.library.bitmap(*dep) {
                    if !matches!(b.state(), bitmap::BitmapState::Failed) {
                        ready = false;
                    }
                }
            }
        }
        let handle = match self.p.shapes.get(&key) {
            Some(reg) if !reg.provisional || !ready => reg.handle,
            old => {
                let old = old.map(|r| r.handle);
                let Player { backend, library, bitmap_handles, .. } = &mut *self.p;
                let backend = backend.as_mut().unwrap();
                if let Some(h) = old {
                    backend.release_shape(h);
                }
                let h = backend.register_shape(def, &Lookup { lib: library, handles: bitmap_handles });
                self.p.shapes.insert(key, ShapeReg { handle: h, provisional: !ready });
                h
            }
        };
        let (sx, sy) = m.axis_scales();
        let bucket = render::bucket_for(sx.max(sy) * 20.0);
        self.emit(Command::DrawShape { shape: handle, bucket, transform: *m, cxform: *cx });
    }
}

/// Filters with sizes and distances in device pixels.
fn scale_filters(filters: &[flint_swf::Filter], s: f32) -> Vec<flint_swf::Filter> {
    use flint_swf::Filter as F;
    filters
        .iter()
        .map(|f| {
            let mut f = f.clone();
            match &mut f {
                F::Blur { blur_x, blur_y, .. } => {
                    *blur_x *= s;
                    *blur_y *= s;
                }
                F::DropShadow { blur_x, blur_y, distance, .. }
                | F::Bevel { blur_x, blur_y, distance, .. }
                | F::GradientGlow { blur_x, blur_y, distance, .. }
                | F::GradientBevel { blur_x, blur_y, distance, .. } => {
                    *blur_x *= s;
                    *blur_y *= s;
                    *distance *= s;
                }
                F::Glow { blur_x, blur_y, .. } => {
                    *blur_x *= s;
                    *blur_y *= s;
                }
                _ => {}
            }
            f
        })
        .collect()
}

/// How far filters reach past the content, device pixels.
fn filter_padding(filters: &[flint_swf::Filter]) -> (f32, f32) {
    use flint_swf::Filter as F;
    let (mut px, mut py) = (0.0f32, 0.0f32);
    for f in filters {
        let (bx, by, passes, dist) = match f {
            F::Blur { blur_x, blur_y, passes } => (*blur_x, *blur_y, *passes, 0.0),
            F::Glow { blur_x, blur_y, passes, .. } => (*blur_x, *blur_y, *passes, 0.0),
            F::DropShadow { blur_x, blur_y, passes, distance, .. }
            | F::Bevel { blur_x, blur_y, passes, distance, .. }
            | F::GradientGlow { blur_x, blur_y, passes, distance, .. }
            | F::GradientBevel { blur_x, blur_y, passes, distance, .. } => (*blur_x, *blur_y, *passes, *distance),
            F::Convolution { matrix_x, matrix_y, .. } => (*matrix_x as f32, *matrix_y as f32, 1, 0.0),
            F::ColorMatrix { .. } => (0.0, 0.0, 0, 0.0),
        };
        let n = passes.max(1) as f32;
        px += bx.min(255.0) * n * 0.5 + dist.abs();
        py += by.min(255.0) * n * 0.5 + dist.abs();
    }
    (px, py)
}

/// Handles one frame-level tag of a timeline (the root's or a sprite's);
/// definition tags go to the library.
fn frame_tag(lib: &mut Library, sprite: &mut SpriteDef, tag: &Tag, version: u8) {
    let tl = &mut sprite.timeline;
    match tag {
        Tag::PlaceObject(p) => tl.place(p, version, lib),
        Tag::RemoveObject { depth, .. } => tl.remove(*depth),
        Tag::ShowFrame => tl.show_frame(),
        Tag::FrameLabel { name, .. } => sprite.labels.push((tl.building_frame(), name.decode(version).into_owned())),
        Tag::DoAction(bytes) => {
            let f = tl.building_frame() as usize;
            if sprite.frame_actions.len() < f {
                sprite.frame_actions.resize(f, Vec::new());
            }
            let r = lib.add_actions(bytes);
            sprite.frame_actions[f - 1].push(r);
        }
        _ => {
            lib.define(tag, version);
        }
    }
}

/// Builds a DefineSprite's timeline from its tag stream.
fn build_sprite(lib: &mut Library, id: CharacterId, frame_count: u16, tags: &[u8], offset: usize, version: u8) -> SpriteDef {
    let mut sprite = SpriteDef { id, frame_count, timeline: Timeline::new(), ..SpriteDef::default() };
    for rec in tag_records(tags, offset) {
        let Ok(rec) = rec else {
            break;
        };
        match parse_tag(&rec, version) {
            Ok((Tag::End, _)) => break,
            // Sprites cannot nest definitions of sprites.
            Ok((Tag::DefineSprite { .. }, _)) => {}
            Ok((tag, _)) => frame_tag(lib, &mut sprite, &tag, version),
            Err(e) => lib.errors.push(format!("{} at {} (sprite {id}): {e}", tag_name(rec.code), rec.offset)),
        }
    }
    sprite
}

/// The parts of the player a frame update touches, borrowed apart.
struct Ctx<'a> {
    tree: &'a mut DisplayTree,
    lib: &'a Library,
    root_tl: &'a Timeline,
    root_frames: u16,
    root_complete: bool,
    decoder: &'a mut dyn ImageDecoder,
    pending: &'a mut Vec<CharacterId>,
    nesting: u32,
}

impl Ctx<'_> {
    fn sprite(&self, id: CharacterId) -> Option<Rc<SpriteDef>> {
        match self.lib.get(id) {
            Some(Character::Sprite(s)) => Some(s.clone()),
            _ => None,
        }
    }

    /// Advances a playing clip one frame, then everything that was under it.
    fn run_clip(&mut self, id: NodeId) {
        let Some(node) = self.tree.get(id) else {
            return;
        };
        let kids: Vec<NodeId> = node.children.values().copied().collect();
        if let NodeKind::Clip(st) = node.kind {
            if st.playing {
                let (total, loops) = if st.sprite == 0 {
                    (self.root_frames, self.root_complete)
                } else {
                    let s = self.sprite(st.sprite);
                    (s.map(|s| s.frame_count.max(s.timeline.frames_loaded()).max(1)).unwrap_or(1), true)
                };
                let next = if st.frame < total {
                    st.frame + 1
                } else if loops && total > 1 {
                    1
                } else {
                    st.frame
                };
                if next != st.frame {
                    self.goto_frame(id, next, next == st.frame + 1);
                }
            }
        }
        for k in kids {
            if let Some(n) = self.tree.get(k) {
                if !n.children.is_empty() || matches!(n.kind, NodeKind::Clip(_)) {
                    self.run_clip(k);
                }
            }
        }
    }

    /// Puts clip `id` on `frame`. `sequential` (one frame forward) only
    /// visits the depths that change; otherwise the whole list is diffed.
    fn goto_frame(&mut self, id: NodeId, frame: u16, sequential: bool) {
        let Some(NodeKind::Clip(mut st)) = self.tree.get(id).map(|n| n.kind) else {
            return;
        };
        st.frame = frame;
        if let Some(n) = self.tree.get_mut(id) {
            n.kind = NodeKind::Clip(st);
        }
        let holder;
        let tl: &Timeline = if st.sprite == 0 {
            self.root_tl
        } else {
            match self.sprite(st.sprite) {
                Some(s) => {
                    holder = s;
                    &holder.timeline
                }
                None => return,
            }
        };
        if sequential {
            let depths: Vec<Depth> = tl.changes_at(frame).to_vec();
            for d in depths {
                let p = tl.placement_at(d, frame);
                self.apply_depth(id, d, p);
            }
        } else {
            let wanted: Vec<(Depth, Placement)> = tl.state_at(frame).collect();
            let stale: Vec<NodeId> = self
                .tree
                .get(id)
                .map(|n| {
                    n.children
                        .iter()
                        .filter(|(d, _)| **d < 0 || **d > u16::MAX as i32 || !wanted.iter().any(|(w, _)| *w as i32 == **d))
                        .map(|(_, c)| *c)
                        .collect()
                })
                .unwrap_or_default();
            for c in stale {
                if self.tree.get(c).is_some_and(|n| n.placed_by_timeline) {
                    self.tree.remove(c);
                }
            }
            for (d, p) in wanted {
                self.apply_depth(id, d, Some(p));
            }
        }
    }

    fn apply_depth(&mut self, parent: NodeId, depth: Depth, p: Option<Placement>) {
        let existing = self.tree.child_at(parent, depth as i32);
        match (existing, p) {
            (Some(e), None) => {
                if self.tree.get(e).is_some_and(|n| n.placed_by_timeline) {
                    self.tree.remove(e);
                }
            }
            (Some(e), Some(p)) => {
                let (by_tl, same) = match self.tree.get(e) {
                    Some(n) => (n.placed_by_timeline, n.place_frame == p.start),
                    None => (false, false),
                };
                if !by_tl {
                    return;
                }
                if same {
                    self.update(e, &p);
                } else {
                    self.tree.remove(e);
                    self.create(parent, depth as i32, p.character, &p.state, p.start, true);
                }
            }
            (None, Some(p)) => {
                self.create(parent, depth as i32, p.character, &p.state, p.start, true);
            }
            (None, None) => {}
        }
    }

    /// Brings a timeline instance up to its placement.
    fn update(&mut self, id: NodeId, p: &Placement) {
        let lib = self.lib;
        let Some(n) = self.tree.get_mut(id) else {
            return;
        };
        let mut changed = apply_state(n, &p.state);
        if n.kind.character() != p.character {
            // Replace: graphics swap their character and keep the instance.
            let kind = match (n.kind, lib.get(p.character)) {
                (NodeKind::Shape(_) | NodeKind::Morph(_) | NodeKind::Bitmap(_) | NodeKind::Text(_), Some(c)) => match c {
                    Character::Shape(_) => Some(NodeKind::Shape(p.character)),
                    Character::Morph(_) => Some(NodeKind::Morph(p.character)),
                    Character::Bitmap(_) => Some(NodeKind::Bitmap(p.character)),
                    Character::Text(_) => Some(NodeKind::Text(p.character)),
                    _ => None,
                },
                _ => None,
            };
            if let Some(k) = kind {
                n.kind = k;
                changed = true;
                self.request_images(k, p.character);
            }
        }
        if changed {
            self.tree.mark_dirty(id);
        }
    }

    /// Creates an instance of `character` at `depth` under `parent`.
    fn create(
        &mut self,
        parent: NodeId,
        depth: i32,
        character: CharacterId,
        state: &PlaceState,
        start: u16,
        by_timeline: bool,
    ) -> Option<NodeId> {
        let kind = match self.lib.get(character)? {
            Character::Shape(_) => NodeKind::Shape(character),
            Character::Morph(_) => NodeKind::Morph(character),
            Character::Bitmap(_) => NodeKind::Bitmap(character),
            Character::Text(_) => NodeKind::Text(character),
            Character::Sprite(_) => NodeKind::Clip(ClipState { sprite: character, frame: 0, playing: true }),
            Character::Button(_) => NodeKind::Button(character),
            Character::EditText(_) => NodeKind::EditText(character),
            _ => return None,
        };
        if matches!(kind, NodeKind::Clip(_) | NodeKind::Button(_)) && self.nesting >= MAX_NESTING {
            return None;
        }
        let mut node = Node::new(kind, depth);
        apply_state(&mut node, state);
        node.placed_by_timeline = by_timeline;
        node.place_frame = start;
        let id = self.tree.insert(parent, depth, node);
        self.request_images(kind, character);
        match kind {
            NodeKind::Clip(_) => {
                self.nesting += 1;
                self.goto_frame(id, 1, false);
                self.nesting -= 1;
            }
            NodeKind::Button(b) => {
                self.nesting += 1;
                self.build_button(id, b);
                self.nesting -= 1;
            }
            _ => {}
        }
        Some(id)
    }

    /// A button's up-state records as its children.
    fn build_button(&mut self, id: NodeId, button: CharacterId) {
        let Some(Character::Button(b)) = self.lib.get(button) else {
            return;
        };
        let b = b.clone();
        for r in b.records.iter().filter(|r| r.states & flint_swf::tags::button::BUTTON_STATE_UP != 0) {
            let mut state = PlaceState { matrix: Matrix::from_swf(&r.matrix), ..PlaceState::default() };
            if let Some(c) = r.color_transform.as_ref() {
                state.cxform = ColorTransform::from_swf(c);
            } else if let Some(c) = b.cxform {
                state.cxform = c;
            }
            if let Some(f) = &r.filters {
                state.filters = Rc::from(f.as_slice());
            }
            if let Some(m) = r.blend_mode {
                state.blend = m;
            }
            self.create(id, r.depth as i32, r.id, &state, 0, false);
        }
    }

    /// Starts decoding the bitmaps a new or changed node draws.
    fn request_images(&mut self, kind: NodeKind, character: CharacterId) {
        let deps: Vec<CharacterId> = match (kind, self.lib.get(character)) {
            (NodeKind::Bitmap(_), _) => vec![character],
            (NodeKind::Shape(_), Some(Character::Shape(s))) => s.bitmap_deps.to_vec(),
            (NodeKind::Morph(_), Some(Character::Morph(m))) => m
                .fills
                .iter()
                .filter_map(|(f, _)| match f {
                    flint_swf::FillStyle::Bitmap { id, .. } => Some(*id),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        for id in deps {
            if let Some(b) = self.lib.bitmap(id) {
                if !b.request(self.decoder) && !self.pending.contains(&id) {
                    self.pending.push(id);
                }
            }
        }
    }
}

/// Copies a placement's state onto a node; true if anything changed.
fn apply_state(n: &mut Node, s: &PlaceState) -> bool {
    let mut changed = false;
    macro_rules! set {
        ($field:ident, $v:expr) => {{
            let v = $v;
            if n.$field != v {
                n.$field = v;
                changed = true;
            }
        }};
    }
    set!(matrix, s.matrix);
    set!(cxform, s.cxform);
    set!(ratio, s.ratio);
    set!(clip_depth, s.clip_depth.map(|d| d as i32));
    set!(blend, s.blend);
    set!(visible, s.visible);
    set!(cache_as_bitmap, s.cache_as_bitmap);
    if n.filters.as_slice() != &*s.filters {
        n.filters = s.filters.to_vec();
        changed = true;
    }
    let name = s.name.as_deref();
    if n.name.as_deref() != name {
        n.name = name.map(str::to_string);
        changed = true;
    }
    changed
}

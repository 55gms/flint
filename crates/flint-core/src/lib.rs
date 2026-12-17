//! Flint core: the character library, the display tree and the frame loop.
//! It never touches the browser; each frame it emits a `CommandList` that a
//! `RenderBackend` draws.

mod audio;
#[cfg(feature = "avm1")]
mod avm;
#[cfg(feature = "avm2")]
pub mod avm2;
pub mod bitmap;
pub mod bounds;
pub mod display;
pub mod drawing;
pub mod events;
pub mod fast;
pub mod features;
mod frame;
pub mod geom;
pub mod hit;
pub mod library;
pub mod morph;
pub mod paths;
pub mod render;
mod rng;
pub mod sheet;
pub mod storage;
pub mod text;
mod fields;
pub mod timeline;

use std::rc::Rc;

use flint_swf::{Header, Rgb, StreamDecoder, SwfError, Tag, TagRecord, parse_tag, tag_name, tag_records};

pub use bitmap::{ImageDecoder, NullImageDecoder, Rgba8Image};
pub use features::{Features, features};
use display::{ClipState, DisplayTree, Node, NodeId, NodeKind};
use events::{Drag, ScriptEvent};
use frame::{Ctx, InitActions};
use fast::{IntMap, IntSet};
use geom::{Bounds, ColorTransform, Matrix};
use library::{Character, CharacterId, Library, ShapeDef, SpriteDef, sibling};
use render::{BitmapHandle, BitmapInfo, BitmapLookup, Command, CommandList, RenderBackend, ShapeHandle, Viewport};
use timeline::Timeline;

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

/// Seeds the bench mode's random numbers: the date its clocks start at, as
/// Ruffle seeds from the time of its creation.
pub const BENCH_SEED: u64 = 1_262_304_000_000;

pub struct PlayerConfig {
    pub image_decoder: Box<dyn ImageDecoder>,
    pub quality: Quality,
    /// Bench mode: seeded random numbers, and getTimer/Date advance by
    /// exactly one frame's time per frame.
    pub bench: bool,
    /// With `bench`: keep the clock on the time `tick` is given instead
    /// (replays that drive the page's clock themselves).
    pub bench_page_clock: bool,
    /// Draw without filters and blend modes, which the Ruffle build the
    /// bench compares with does not draw.
    pub plain: bool,
    /// Milliseconds since the epoch at start (Date), and the local
    /// timezone's offset from UTC in minutes.
    pub epoch_ms: f64,
    pub tz_offset_min: f64,
    /// The URL the movie was fetched from: relative loads resolve
    /// against it.
    pub url: String,
    /// The URL `_url` reports and SharedObject keys are computed from.
    /// Pages that move a game from Ruffle set it to the URL Ruffle was
    /// given, so existing saves keep their keys. Empty: `url`.
    pub movie_url: String,
    /// SharedObject storage.
    pub storage: Box<dyn storage::Storage>,
    /// Wall clock for script timeouts (ms, any origin).
    pub wall_clock: Option<fn() -> f64>,
    /// Random numbers in [0, 1) outside bench mode.
    pub random: Option<fn() -> f64>,
    /// The page can load device fonts (`Request::LoadFont`): the first
    /// frame waits for them.
    pub fonts: bool,
    /// FlashVars (`key`, `value`) exposed on `_root` (AVM1) and
    /// `loaderInfo.parameters` (AVM2).
    pub params: Vec<(String, String)>,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        PlayerConfig {
            image_decoder: Box::new(NullImageDecoder),
            quality: Quality::High,
            bench: false,
            bench_page_clock: false,
            plain: false,
            epoch_ms: 0.0,
            tz_offset_min: 0.0,
            url: String::new(),
            movie_url: String::new(),
            storage: Box::new(storage::MemoryStorage::default()),
            wall_clock: None,
            random: None,
            fonts: false,
            params: Vec::new(),
        }
    }
}

/// Something the page must do for the movie.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// getURL to an http(s) page: open it in a new tab.
    Navigate { url: String, target: String },
    /// fscommand.
    FsCommand { command: String, args: String },
    /// A script error worth a `flint:error` event (kind, message).
    Error { kind: String, message: String },
    /// trace() output.
    Trace(String),
    /// Fetch device font `fonts/<file>.ttf` and pass it to
    /// `add_device_font(face, bytes)`.
    LoadFont { face: usize, file: &'static str },
    /// Fetch `url` (relative to the movie's URL) and pass the body to
    /// `load_done(id, …)`. `body` is sent with POST.
    Load { id: u32, url: String, method: String, body: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub frame: u16,
    pub nodes: usize,
    pub draw_commands: usize,
}

/// Time after a frame given to rendering that was put off.
const SPARE_MS: f64 = 4.0;
/// How long the first frame waits for device fonts.
const FONT_WAIT_MS: f64 = 2000.0;

/// The unit square's side, twips.
const UNIT: i32 = 1000;

/// AS3 movies up to this long keep their uncompressed file for
/// LoaderInfo.bytes whatever their scripts look like: small wrappers load
/// the real game from encrypted data, whose scripts cannot be seen.
#[cfg(feature = "avm2")]
const KEEP_BODY_MAX: u32 = 4 << 20;

/// An ABC's constants include the string "bytes" (its length, then itself),
/// without which its code cannot name LoaderInfo.bytes. Larger movies decide
/// by their first script, before the artwork that makes them large arrives.
#[cfg(feature = "avm2")]
fn names_bytes(abc: &[u8]) -> bool {
    abc.windows(6).any(|w| w == b"\x05bytes")
}

/// Pictures up to this size each way fit a texture on every WebGL2 device,
/// so they can be read back whole.
#[cfg(feature = "avm2")]
const TEXTURE_MIN: u32 = 2048;

/// How long a frame may wait for its images before it is drawn without them.
pub const IMAGE_WAIT_MS: f64 = 500.0;
/// Most frames one `tick` call runs.
pub const MAX_FRAMES_PER_TICK: u32 = 4;
pub struct Player {
    config: PlayerConfig,
    decoder: StreamDecoder,
    header: Option<Header>,
    library: Library,
    root: SpriteDef,
    /// `ScriptLimits` (max recursion depth, timeout seconds) from the SWF.
    #[cfg_attr(not(feature = "avm1"), allow(dead_code))]
    script_limits: Option<(u16, u16)>,
    /// The Root's `End` tag has been read.
    complete: bool,
    tree: DisplayTree,
    background: Rgb,
    acc_ms: f64,
    wait_ms: f64,
    started: bool,
    pending_images: Vec<CharacterId>,
    /// BitmapData objects by character id: each is a bitmap character the
    /// script made, kept with whether it has alpha.
    #[cfg_attr(not(feature = "avm1"), allow(dead_code))]
    script_bitmaps: IntMap<CharacterId, bool>,
    /// Bitmaps attached with smoothing on.
    smooth_bitmaps: IntSet<CharacterId>,
    /// Registered bitmaps whose new pixels the renderer does not have yet.
    stale_bitmaps: IntSet<CharacterId>,
    /// The inverse of stale_bitmaps. Script reads must first fetch these from the renderer.
    #[cfg(feature = "avm2")]
    gpu_bitmaps: IntSet<CharacterId>,
    /// DoInitAction blocks of the root, by frame.
    init: InitActions,
    backend: Option<Box<dyn RenderBackend>>,
    shapes: IntMap<ShapeKey, ShapeReg>,
    bitmap_handles: IntMap<CharacterId, BitmapHandle>,
    list: CommandList,
    /// Scratch stack for `Drawer::children`, avoiding per-container Vec allocations each frame.
    render_kids: Vec<(NodeId, i32, Option<i32>)>,
    /// True when the rendered frame may differ from the last `render()` call.
    needs_draw: bool,
    /// Bumped whenever an image arrives, so cached layers redraw.
    image_epoch: u32,
    /// Clips in creation order; each frame runs them newest first.
    exec: Vec<NodeId>,
    /// Work for the script engine, in order.
    script_events: Vec<ScriptEvent>,
    /// Nodes taken off the list this frame, freed after their unload
    /// handlers ran.
    graveyard: Vec<NodeId>,
    /// Counter for default instance names (`instance1` …).
    instances: u32,
    /// getTimer, ms.
    clock_ms: f64,
    /// Wall clock when `clock_ms` last moved, and the last time scripts
    /// were given.
    clock_wall: f64,
    script_ms: f64,
    #[cfg_attr(not(feature = "avm1"), allow(dead_code))]
    rng: rng::BenchRng,
    /// Stage pixels.
    mouse: (f32, f32),
    mouse_down: bool,
    /// The mouse has been over the stage (until then nothing is picked).
    mouse_seen: bool,
    hover: Option<NodeId>,
    pressed: Option<NodeId>,
    keys: [bool; 256],
    last_key: (u8, u32),
    drag: Option<Drag>,
    /// What the page must do (navigation, fscommand, errors, traces).
    pub requests: Vec<Request>,
    /// Drawing API shapes registered with the backend: node, version.
    drawn: IntMap<NodeId, (u32, ShapeHandle)>,
    /// Loaded device fonts by face (`text::DEVICE_FILES`).
    device_fonts: [Option<Rc<library::FontDef>>; 5],
    /// Bumped when a device font arrives, so fields lay out again.
    font_gen: u32,
    /// Faces already requested from the page.
    fonts_requested: u8,
    /// Time the first frame has waited for device fonts.
    font_wait_ms: f64,
    /// The text field with keyboard focus.
    focus: Option<NodeId>,
    /// A drag-selection in the focused field is in progress.
    selecting: bool,
    /// A unit square, for text field boxes, carets and clipping.
    unit_square: Option<Rc<library::ShapeDef>>,
    audio: audio::Audio,
    #[cfg(feature = "avm1")]
    avm: Option<Box<flint_avm1::Avm1>>,
    #[cfg(feature = "avm1")]
    loads: avm::Loads,
    /// The ActionScript 3 VM and what it keeps; only for AS3 movies.
    #[cfg(feature = "avm2")]
    vm2: Option<Box<flint_avm2::Avm2>>,
    #[cfg(feature = "avm2")]
    as3: Option<Box<avm2::State>>,
    #[cfg(feature = "avm2")]
    legacy_bytes: Option<usize>,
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
    /// The shape whose fills are looked up (they name bitmaps of its SWF).
    of: CharacterId,
    handles: &'a IntMap<CharacterId, BitmapHandle>,
}

impl BitmapLookup for Lookup<'_> {
    fn bitmap(&self, id: u16) -> Option<BitmapInfo> {
        let id = sibling(self.of, id);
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
            script_limits: None,
            complete: false,
            tree: DisplayTree::new(root),
            background: Rgb { r: 255, g: 255, b: 255 },
            acc_ms: 0.0,
            wait_ms: 0.0,
            started: false,
            pending_images: Vec::new(),
            script_bitmaps: IntMap::default(),
            smooth_bitmaps: IntSet::default(),
            stale_bitmaps: IntSet::default(),
            #[cfg(feature = "avm2")]
            gpu_bitmaps: IntSet::default(),
            init: InitActions::default(),
            backend: None,
            shapes: IntMap::default(),
            bitmap_handles: IntMap::default(),
            list: CommandList::default(),
            render_kids: Vec::new(),
            needs_draw: true,
            image_epoch: 0,
            exec: Vec::new(),
            script_events: Vec::new(),
            graveyard: Vec::new(),
            instances: 0,
            clock_ms: 0.0,
            clock_wall: 0.0,
            script_ms: 0.0,
            rng: rng::BenchRng::new(BENCH_SEED),
            mouse: (0.0, 0.0),
            mouse_down: false,
            mouse_seen: false,
            hover: None,
            pressed: None,
            keys: [false; 256],
            last_key: (0, 0),
            drag: None,
            requests: Vec::new(),
            drawn: IntMap::default(),
            device_fonts: Default::default(),
            font_gen: 0,
            fonts_requested: 0,
            font_wait_ms: 0.0,
            focus: None,
            selecting: false,
            unit_square: None,
            audio: audio::Audio::default(),
            #[cfg(feature = "avm1")]
            avm: Some(Box::new(flint_avm1::Avm1::new())),
            #[cfg(feature = "avm1")]
            loads: avm::Loads::default(),
            #[cfg(feature = "avm2")]
            vm2: None,
            #[cfg(feature = "avm2")]
            as3: None,
            #[cfg(feature = "avm2")]
            legacy_bytes: None,
        }
    }

    /// The backend shapes and bitmaps register with as they are first drawn.
    pub fn attach_backend(&mut self, backend: Box<dyn RenderBackend>) {
        #[cfg(feature = "avm2")]
        for id in self.gpu_bitmaps.clone() {
            self.sync_bitmap(id);
        }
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
            let clock = self.config.wall_clock;
            let start = clock.map(|c| c());
            b.idle(&mut || clock.zip(start).is_none_or(|(c, t)| c() - t < SPARE_MS));
        }
    }

    /// Runs deferred renderer work without redrawing the canvas.
    pub fn idle(&mut self) {
        if let Some(b) = self.backend.as_mut() {
            let clock = self.config.wall_clock;
            let start = clock.map(|c| c());
            b.idle(&mut || clock.zip(start).is_none_or(|(c, t)| c() - t < SPARE_MS));
        }
    }

    /// True when the movie state has changed since the last `render()`.
    pub fn needs_draw(&self) -> bool {
        self.needs_draw || self.tree.dirty || !self.stale_bitmaps.is_empty() || self.focused_field().is_some()
    }

    pub fn resize(&mut self, width_px: u32, height_px: u32) {
        self.needs_draw = true;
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
        self.decoder.close();
        r
    }

    pub fn header(&self) -> Option<&Header> {
        self.header.as_ref()
    }

    pub fn bytes_in(&self) -> usize {
        #[cfg(feature = "avm2")]
        if let Some(bytes) = self.legacy_bytes {
            return bytes;
        }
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
        self.needs_draw = true;
        if let Some(b) = self.backend.as_mut() {
            b.set_quality(q);
        }
    }

    /// The root's current frame (0 before the first).
    pub fn frame(&self) -> u16 {
        let root = self.tree.root();
        #[cfg(feature = "avm2")]
        let root = if self.started { self.as3.as_ref().map_or(root, |s| s.main) } else { root };
        match self.tree.get(root).map(|n| n.kind) {
            Some(NodeKind::Clip(s)) => s.frame,
            _ => 0,
        }
    }

    /// The first frame has been put on the display list.
    pub fn started(&self) -> bool {
        self.started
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

    /// Playback and control tags handled by `root_tag` and `frame_tag`.
    pub const SUPPORTED_PLAYER_TAGS: &[&str] = &[
        "End",
        "FileAttributes",
        "DoABC",
        "DoABC2",
        "SymbolClass",
        "SetBackgroundColor",
        "ScriptLimits",
        "DoInitAction",
        "DefineSprite",
        "PlaceObject",
        "PlaceObject2",
        "PlaceObject3",
        "RemoveObject",
        "RemoveObject2",
        "ShowFrame",
        "DefineSceneAndFrameLabelData",
        "FrameLabel",
        "DoAction",
        "StartSound",
        "StartSound2",
        "SoundStreamHead",
        "SoundStreamHead2",
        "SoundStreamBlock",
        "Unknown(253)",
        "Unknown(255)",
    ];

    /// Authoring, debugging and rendering-hint tags parsed cleanly and ignored
    /// by the player (no playback effect).
    pub const IGNORED_METADATA_TAGS: &[&str] = &[
        "Protect",
        "ProductInfo",
        "Metadata",
        "DebugID",
        "EnableDebugger",
        "EnableDebugger2",
        "DefineFontAlignZones",
        "DefineFontName",
        "CSMTextSettings",
    ];

    fn root_tag(&mut self, rec: TagRecord) {
        let version = self.version();
        self.library.begin_tag(&rec);
        let tag = match parse_tag(&rec, version) {
            Ok((t, _)) => t,
            Err(e) => {
                self.library.errors.push(format!("{} at {}: {e}", tag_name(rec.code), rec.offset));
                return;
            }
        };
        match &tag {
            Tag::End => self.complete = true,
            #[cfg(feature = "avm2")]
            Tag::FileAttributes { is_as3: true, .. } if version >= 9 && !self.started => {
                self.decoder.retain_body();
                self.as3 = Some(Box::new(avm2::State::new()));
            }
            #[cfg(feature = "avm2")]
            Tag::DoAbc { data, .. } => {
                let f = self.root.timeline.building_frame();
                let first = self.as3.as_ref().is_some_and(|s| s.swfs[0].tags.is_empty());
                let len = self.header.as_ref().map_or(0, |h| h.uncompressed_len);
                if first && len > KEEP_BODY_MAX && !names_bytes(data) {
                    self.decoder.release_body();
                }
                avm2::script_tag(self, 0, f, &tag);
            }
            #[cfg(feature = "avm2")]
            Tag::SymbolClass(_) => {
                let f = self.root.timeline.building_frame();
                avm2::script_tag(self, 0, f, &tag);
                frame_tag(&mut self.library, &mut self.root, &tag, version);
            }
            Tag::Unknown { data, .. } => {
                self.library.add_actions(data);
            }
            // AS3 can construct a symbol and immediately snapshot it with
            // BitmapData.draw. Start asynchronous image decoding at definition
            // time so scripts do not capture an empty image on first use.
            #[cfg(feature = "avm2")]
            Tag::DefineBits { id, .. } | Tag::DefineBitsJpeg2 { id, .. } | Tag::DefineBitsJpeg3 { id, .. }
                if self.as3.is_some() =>
            {
                self.library.define(&tag, version);
                if let Some(b) = self.library.bitmap(*id as CharacterId) {
                    b.request(self.config.image_decoder.as_mut());
                }
            }
            Tag::SetBackgroundColor(c) => {
                self.background = *c;
                self.needs_draw = true;
            }
            Tag::ScriptLimits { max_recursion, timeout_secs } => {
                self.script_limits = Some((*max_recursion, *timeout_secs));
                #[cfg(feature = "avm1")]
                if let Some(avm) = &mut self.avm {
                    if *max_recursion > 0 {
                        avm.max_recursion = *max_recursion as usize;
                    }
                    if *timeout_secs > 0 {
                        avm.timeout_ms = *timeout_secs as f64 * 1000.0;
                    }
                }
                #[cfg(feature = "avm2")]
                if let Some(vm) = &mut self.vm2 {
                    if *max_recursion > 0 {
                        vm.max_depth = *max_recursion as u32;
                    }
                    if *timeout_secs > 0 {
                        vm.time_limit_ms = *timeout_secs as f64 * 1000.0;
                    }
                }
            }
            Tag::DoInitAction { sprite_id, actions } => {
                let r = self.library.add_actions(actions);
                let f = self.root.timeline.building_frame();
                self.init.list.push((f, *sprite_id as CharacterId, r));
                self.init.done.push(false);
            }
            Tag::DefineSprite { id, frame_count, tags } => {
                let id = *id as CharacterId;
                let sprite = build_sprite(&mut self.library, id, *frame_count, tags, rec.data_offset() + 4, version);
                self.library.insert(id, Character::Sprite(Rc::new(sprite)));
            }
            Tag::DefineSound { id, .. } => {
                frame_tag(&mut self.library, &mut self.root, &tag, version);
                // Every codec is queued: `update_audio` registers them within a
                // per-frame time budget, so a synchronous decode (PCM, ADPCM,
                // Nellymoser) lands during loading rather than in the frame
                // that first plays the sound.
                self.audio.preload.push_back(*id as CharacterId);
            }
            _ => frame_tag(&mut self.library, &mut self.root, &tag, version),
        }
    }

    fn poll_images(&mut self) {
        for (id, img) in self.config.image_decoder.poll() {
            self.image_epoch = self.image_epoch.wrapping_add(1);
            self.needs_draw = true;
            if let Some(b) = self.library.bitmap(id) {
                let mut img = img;
                if img.premultiplied.len() != (img.width * img.height * 4) as usize {
                    img = Rgba8Image { width: 0, height: 0, premultiplied: Vec::new() };
                }
                b.deliver(img);
            }
            // Onto the GPU now: one copy less to keep, and no upload to wait
            // for when the picture first shows.
            if self.one_copy(id) {
                Drawer { p: self, view_scale: 1.0, view: Matrix::IDENTITY }.bitmap(id);
            }
        }
        let lib = &self.library;
        self.pending_images.retain(|id| matches!(lib.bitmap(*id).map(|b| b.state()), Some(bitmap::BitmapState::Pending)));
        if self.pending_images.is_empty() {
            self.wait_ms = 0.0;
        }
    }

    /// A library picture of an AS3 movie needs no copy besides its texture:
    /// nothing changes it, and the one script use (`new` on its class) can
    /// read it back (`library_pixels`).
    fn one_copy(&self, id: CharacterId) -> bool {
        #[cfg(feature = "avm2")]
        return self.as3.is_some()
            && !self.script_bitmaps.contains_key(&id)
            && self.library.bitmap(id).is_some_and(|b| b.width.get().max(b.height.get()) <= TEXTURE_MIN);
        #[cfg(not(feature = "avm2"))]
        {
            let _ = id;
            false
        }
    }

    /// A library picture's pixels, fetched from its texture if only that has
    /// them.
    #[cfg(feature = "avm2")]
    fn library_pixels(&mut self, id: CharacterId) -> Option<Rc<Rgba8Image>> {
        let b = self.library.bitmap(id)?;
        if let (bitmap::BitmapState::Uploaded, Some(h), Some(backend)) =
            (b.state(), self.bitmap_handles.get(&id), self.backend.as_mut())
        {
            let (width, height) = (b.width.get(), b.height.get());
            let mut img = Rgba8Image { width, height, premultiplied: vec![0; (width * height * 4) as usize] };
            if backend.read_bitmap(*h, &mut img) {
                b.deliver(img);
            }
        }
        b.image()
    }

    pub(crate) fn ctx(&mut self) -> Ctx<'_> {
        let version = self.header.as_ref().map(|h| h.version).unwrap_or(10);
        Ctx {
            tree: &mut self.tree,
            lib: &self.library,
            root: &self.root,
            root_frames: if self.complete {
                self.root.timeline.frames_loaded().max(1)
            } else {
                self.root.timeline.frames_loaded()
            },
            root_complete: self.complete,
            decoder: self.config.image_decoder.as_mut(),
            pending: &mut self.pending_images,
            nesting: 0,
            events: &mut self.script_events,
            exec: &mut self.exec,
            graveyard: &mut self.graveyard,
            instances: &mut self.instances,
            init: &mut self.init,
            version,
            sounds: &mut self.audio.cmds,
        }
    }

    fn frame_ms(&self) -> f64 {
        let fps = self.header.as_ref().map(|h| h.frame_rate).unwrap_or(24.0);
        #[cfg(feature = "avm2")]
        let fps = self.as3.as_ref().and_then(|s| s.frame_rate).map_or(fps, |f| f as f32);
        let fps = if fps.is_finite() && fps >= 0.01 { fps } else { 12.0 };
        1000.0 / fps as f64
    }

    /// The root's first frame: placements, its actions, then its load
    /// event (after the actions, so `_root.onLoad` set there runs).
    fn start(&mut self) {
        self.needs_draw = true;
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return avm2::start(self);
        }
        let root = self.tree.root();
        let mut c = self.ctx();
        c.exec.push(root);
        c.events.push(ScriptEvent::Created { node: root, init: Vec::new(), construct: Vec::new() });
        c.frame_actions_part(root, 1, frame::Part::Early);
        c.goto_frame(root, 1, false, false);
        c.frame_actions_part(root, 1, frame::Part::Late);
        c.clip_event(root, events::ClipEvent::Load);
        if let Some(n) = self.tree.get_mut(root) {
            n.script.initialized = true;
        }
        self.started = true;
        #[cfg(feature = "avm1")]
        if !self.config.params.is_empty() {
            if let Some(mut avm) = self.avm.take() {
                let obj = avm.clip_object(self, avm::pack(root));
                for (k, v) in &self.config.params {
                    avm.define(obj, k, flint_avm1::Value::str(v), 0);
                }
                self.avm = Some(avm);
            }
        }
        self.run_scripts();
        self.sync_bound_fields();
        self.update_audio();
        self.end_frame();
    }

    /// One frame of the AVM1 cycle: every clip (newest first) gets its
    /// enterFrame event and moves its timeline on; then the queued
    /// actions run.
    fn run_frame(&mut self) {
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return avm2::run_frame(self);
        }
        self.exec.retain(|id| self.tree.get(*id).is_some_and(|n| !n.script.removed));
        let list: Vec<NodeId> = self.exec.iter().rev().copied().collect();
        for id in list {
            self.ctx().run_frame(id);
        }
        self.run_scripts();
        self.frame_hover();
        self.sync_bound_fields();
        self.update_audio();
        if let Some(f) = self.focused_field() {
            // The caret blinks: a cached ancestor must redraw.
            self.tree.mark_dirty(f);
        }
        self.end_frame();
    }

    /// Frees removed nodes and lets the collector run.
    fn end_frame(&mut self) {
        for id in std::mem::take(&mut self.graveyard) {
            self.tree.remove(id);
        }
        if !self.drawn.is_empty() {
            let tree = &self.tree;
            let mut dead = Vec::new();
            self.drawn.retain(|id, (_, h)| {
                let keep = tree.contains(*id);
                if !keep {
                    dead.push(*h);
                }
                keep
            });
            if let Some(b) = self.backend.as_mut() {
                for h in dead {
                    b.release_shape(h);
                }
            }
        }
        self.collect_garbage();
    }

    #[cfg(not(feature = "avm1"))]
    fn run_scripts(&mut self) {
        self.script_events.clear();
    }

    #[cfg(not(feature = "avm1"))]
    fn script_clip_is_button(&mut self, _id: NodeId) -> bool {
        false
    }

    #[cfg(not(feature = "avm1"))]
    fn run_timers(&mut self) {}

    #[cfg(not(feature = "avm1"))]
    fn collect_garbage(&mut self) {}

    fn version(&self) -> u8 {
        self.header.as_ref().map(|h| h.version).unwrap_or(10)
    }

    /// The movie has DoInitAction blocks.
    pub fn has_init_actions(&self) -> bool {
        !self.init.list.is_empty()
    }

    /// getTimer: ms since the movie started.
    pub fn timer_ms(&self) -> f64 {
        self.clock_ms
    }

    /// Advances whole frames at the movie's frame rate, at most
    /// `MAX_FRAMES_PER_TICK` per call. The first frame goes on the display
    /// list as soon as its tags are in. A frame whose images are still
    /// decoding holds the timeline for up to `IMAGE_WAIT_MS`.
    pub fn tick(&mut self, dt_ms: f64) {
        self.poll_images();
        if !self.started {
            if self.frames_loaded() >= 1 {
                // Device fonts first, so scripts measuring text (textWidth,
                // autoSize) see real metrics from frame 1.
                if self.config.fonts && !self.device_fonts_ready() {
                    self.request_fonts(0b11111);
                    self.font_wait_ms += dt_ms.max(0.0);
                    let limit = if self.config.bench { 10_000.0 } else { FONT_WAIT_MS };
                    if self.font_wait_ms < limit {
                        return;
                    }
                }
                self.start();
                self.acc_ms = 0.0;
            }
            return;
        }
        let frame_ms = self.frame_ms();
        if !self.frame_clock() {
            self.clock_ms += dt_ms.max(0.0);
            if let Some(wall) = self.config.wall_clock {
                self.clock_wall = wall();
            }
        }
        self.advance(dt_ms, frame_ms);
        // Time passes for the timeline first, then for timers, as in Ruffle.
        self.run_timers();
    }

    /// The time scripts see. It runs on while they do (some games hold a
    /// frame in a loop until enough time has passed) and never goes back.
    fn script_clock(&mut self) -> f64 {
        let mut t = self.clock_ms;
        if let (Some(wall), true, false) = (self.config.wall_clock, self.started, self.frame_clock()) {
            if self.clock_wall > 0.0 {
                // At most a second: an event can come long after a pause.
                t += (wall() - self.clock_wall).clamp(0.0, 1000.0);
            }
            t = t.max(self.script_ms);
            self.script_ms = t;
        }
        t
    }

    /// getTimer and Date advance a frame's time per frame (bench mode).
    fn frame_clock(&self) -> bool {
        self.config.bench && !self.config.bench_page_clock
    }

    fn advance(&mut self, dt_ms: f64, frame_ms: f64) {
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
        let wall = self.config.wall_clock;
        let t0 = wall.map(|w| w());
        while self.acc_ms >= frame_ms && n < MAX_FRAMES_PER_TICK {
            self.acc_ms -= frame_ms;
            self.step();
            n += 1;
            if !self.pending_images.is_empty() {
                break;
            }
            // Scripts too slow for the frame rate: the movie slows down and
            // shows every frame, as in Flash, rather than falling further
            // behind with each catch-up.
            if wall.zip(t0).is_some_and(|(w, t)| w() - t >= frame_ms) {
                self.acc_ms = self.acc_ms.min(frame_ms);
                break;
            }
        }
        if n == MAX_FRAMES_PER_TICK {
            self.acc_ms = self.acc_ms.min(frame_ms);
        }
    }

    /// The frame shown now has images still decoding: the page should keep
    /// the last picture rather than show it with holes.
    pub fn images_pending(&self) -> bool {
        let lib = &self.library;
        self.pending_images.iter().any(|id| matches!(lib.bitmap(*id).map(|b| b.state()), Some(bitmap::BitmapState::Pending)))
    }

    /// Runs exactly one frame (the dev viewer's step).
    pub fn step(&mut self) {
        if !self.started {
            self.tick(0.0);
            return;
        }
        if self.frame_clock() {
            self.clock_ms += self.frame_ms();
        }
        self.run_frame();
        self.needs_draw = true;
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

    /// A device pixel of the viewport in stage pixels.
    pub fn stage_point(&self, vp: &Viewport, x_px: f32, y_px: f32) -> (f32, f32) {
        let inv = self.view_matrix(vp).invert().unwrap_or_default();
        let (x, y) = inv.apply(x_px, y_px);
        (x / 20.0, y / 20.0)
    }

    /// The URL the movie was fetched from (relative loads).
    pub fn set_url(&mut self, url: &str) {
        self.config.url = url.to_string();
    }

    /// The URL the movie was fetched from.
    pub fn url(&self) -> &str {
        &self.config.url
    }

    /// The URL `_url` reports and SharedObject keys use (see
    /// `PlayerConfig::movie_url`).
    pub fn set_movie_url(&mut self, url: &str) {
        self.config.movie_url = url.to_string();
    }

    /// The movie which issued a relative request, if it is a loaded AVM1 child.
    #[cfg(feature = "avm2")]
    pub fn request_movie_url(&self, id: u32) -> Option<&str> {
        self.as3.as_ref()?.swfs.iter()
            .find(|w| w.legacy.as_ref().is_some_and(|m| m.loads.pending.contains_key(&id)))
            .map(|w| w.url.as_str())
    }

    /// The page finished a `Request::Load`: the body, or why it failed.
    pub fn load_done(&mut self, id: u32, result: Result<Vec<u8>, String>) {
        #[cfg(feature = "avm2")]
        if let Some(s) = self.as3.as_mut() {
            for movie in s.swfs.iter_mut().filter_map(|w| w.legacy.as_mut()) {
                if movie.loads.pending.contains_key(&id) {
                    movie.loads.done.push((id, result));
                    return;
                }
            }
            s.net.done.push((id, result));
            return;
        }
        #[cfg(feature = "avm1")]
        self.loads.done.push((id, result));
        #[cfg(not(feature = "avm1"))]
        let _ = (id, result);
    }

    /// Writes every SharedObject to storage (the page is being hidden or
    /// closed), as Ruffle does on unload.
    pub fn flush_shared_objects(&mut self) {
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return avm2::flush(self);
        }
        #[cfg(feature = "avm1")]
        if let Some(mut avm) = self.avm.take() {
            avm.flush_shared_objects(self);
            self.avm = Some(avm);
        }
    }

    /// Takes what the page must do since the last call.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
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
            let mut d = Drawer { p: self, view_scale: view.a * 20.0, view };
            d.node(root, &view, &ColorTransform::IDENTITY, false);
        }
        self.needs_draw = false;
        self.tree.dirty = false;
        &self.list
    }

    /// Draws a display object's content or a bitmap on a transparent image
    /// (BitmapData.draw). `m` maps the source's pixels to the image's.
    #[cfg(feature = "avm1")]
    fn draw_image(&mut self, w: u32, h: u32, source: DrawSource, m: [f32; 6], cx: ColorTransform) -> Option<Rgba8Image> {
        self.backend.as_ref()?;
        let list = self.image_list(w, h, source, m, cx);
        self.backend.as_mut()?.draw_to_image(&list)
    }

    #[cfg(feature = "avm1")]
    fn image_list(&mut self, w: u32, h: u32, source: DrawSource, m: [f32; 6], cx: ColorTransform) -> CommandList {
        let view = Matrix { a: m[0] / 20.0, b: m[1] / 20.0, c: m[2] / 20.0, d: m[3] / 20.0, tx: m[4], ty: m[5] };
        let list = CommandList { viewport: Viewport { width_px: w, height_px: h, dpr: 1.0 }, ..CommandList::default() };
        let frame = std::mem::replace(&mut self.list, list);
        let mut d = Drawer { p: self, view_scale: m[0].abs(), view };
        match source {
            DrawSource::Bitmap(b) => d.character(b, 0, &view, &cx),
            // The source's own matrix and colour are not applied.
            DrawSource::Node(id) => match d.p.tree.get(id).map(|n| (n.kind, n.ratio)) {
                Some((NodeKind::Clip(_), _)) => {
                    d.drawing(id, &view, &cx);
                    d.children(id, &view, &cx, false);
                }
                Some((NodeKind::Button(_), _)) => d.children(id, &view, &cx, false),
                Some((NodeKind::EditText(_), _)) => d.edit_text(id, &view, &cx),
                Some((k, ratio)) => d.character(k.character(), ratio, &view, &cx),
                None => {}
            },
        }
        std::mem::replace(&mut self.list, frame)
    }

    /// Draws one character on its own (library contact sheets): `m` maps
    /// its twips to device pixels.
    pub fn draw_character(&mut self, id: CharacterId, ratio: u16, m: &Matrix, cx: &ColorTransform) {
        let mut d = Drawer { p: self, view_scale: 1.0, view: Matrix::IDENTITY };
        d.character(id, ratio, m, cx);
    }

    /// Draws a shape that is not in the library (contact sheet masks),
    /// registered once under `key`.
    pub fn draw_own_shape(&mut self, key: ShapeKey, def: &Rc<ShapeDef>, m: &Matrix) {
        let mut d = Drawer { p: self, view_scale: 1.0, view: Matrix::IDENTITY };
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

/// What `Player::draw_image` draws.
#[cfg(feature = "avm1")]
#[derive(Clone, Copy)]
enum DrawSource {
    Node(NodeId),
    Bitmap(CharacterId),
}

/// The render traversal: depth order, matrices and colour transforms
/// multiplied down the tree, masks through the stencil, layers for filters,
/// blend modes and cacheAsBitmap.
struct Drawer<'a> {
    p: &'a mut Player,
    /// Device pixels per stage pixel, for filter sizes.
    view_scale: f32,
    /// Stage twips to device pixels.
    view: Matrix,
}

impl Drawer<'_> {
    fn emit(&mut self, c: Command) {
        self.p.list.commands.push(c);
    }

    fn children(&mut self, parent: NodeId, m: &Matrix, cx: &ColorTransform, in_mask: bool) {
        let start = self.p.render_kids.len();
        if let Some(n) = self.p.tree.get(parent) {
            for c in n.kids() {
                if let Some(cn) = self.p.tree.get(c) {
                    self.p.render_kids.push((c, cn.depth, cn.clip_depth));
                }
            }
        }
        let end = self.p.render_kids.len();
        if start == end {
            return;
        }
        let mut masks: Vec<(i32, NodeId)> = Vec::new();
        for i in start..end {
            let (k, depth, clip) = self.p.render_kids[i];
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
        self.p.render_kids.truncate(start);
    }

    fn node(&mut self, id: NodeId, parent_m: &Matrix, parent_cx: &ColorTransform, in_mask: bool) {
        let Some(n) = self.p.tree.get(id) else {
            return;
        };
        if !n.visible && !in_mask {
            return;
        }
        // A setMask mask is drawn only as its maskee's mask.
        if n.script.is_mask && !in_mask {
            return;
        }
        let masked_by = if in_mask { None } else { n.script.masked_by.filter(|m| self.p.tree.contains(*m)) };
        if let Some(mk) = masked_by {
            let pw = match self.p.tree.get(mk).and_then(|n| n.parent) {
                Some(p) => self.p.world_matrix(p),
                None => Matrix::IDENTITY,
            };
            let mm = self.view.mul(&pw);
            self.emit(Command::PushMask);
            self.node(mk, &mm, &ColorTransform::IDENTITY, true);
            self.emit(Command::ActivateMask);
            self.node_inner(id, parent_m, parent_cx, in_mask);
            self.emit(Command::DeactivateMask);
            self.node(mk, &mm, &ColorTransform::IDENTITY, true);
            self.emit(Command::PopMask);
            return;
        }
        self.node_inner(id, parent_m, parent_cx, in_mask);
    }

    fn node_inner(&mut self, id: NodeId, parent_m: &Matrix, parent_cx: &ColorTransform, in_mask: bool) {
        let Some(n) = self.p.tree.get(id) else {
            return;
        };
        let scroll = n.scroll;
        let m = parent_m.mul(&n.inner_matrix());
        let cx = parent_cx.mul(&n.cxform);
        let kind = n.kind;
        let ratio = n.ratio;
        let layered = !in_mask && n.needs_layer() && !self.p.config.plain;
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
                // Filtered children draw past their own bounds too.
                let scale = self.view_scale;
                let pad = |n: &display::Node| {
                    if n.filters.is_empty() { (0.0, 0.0) } else { filter_padding(&scale_filters(&n.filters, scale)) }
                };
                let bounds = bounds::drawn_bounds(&self.p.tree, &self.p.library, id, &m, &pad).grow(px + 2.0, py + 2.0);
                let sig = (m, cx, self.p.image_epoch);
                let stale = n.dirty || n.cached != Some(sig);
                if stale {
                    self.emit(Command::DropCache(id));
                }
                if let Some(nm) = self.p.tree.get_quietly(id) {
                    nm.dirty = false;
                    nm.cached = Some(sig);
                }
                self.emit(Command::PushLayer { filters, bounds, cache_key: Some(id) });
                pushed_layer = true;
            }
        }
        if let (Some(r), false) = (scroll, in_mask) {
            self.emit(Command::PushMask);
            self.rect(&m, r, 0, &ColorTransform::IDENTITY);
            self.emit(Command::ActivateMask);
        }
        match kind {
            NodeKind::Clip(_) => {
                self.drawing(id, &m, &cx);
                self.children(id, &m, &cx, in_mask);
            }
            NodeKind::Button(_) => self.children(id, &m, &cx, in_mask),
            NodeKind::EditText(_) => self.edit_text(id, &m, &cx),
            k => self.character(k.character(), ratio, &m, &cx),
        }
        if let (Some(r), false) = (scroll, in_mask) {
            self.emit(Command::DeactivateMask);
            self.rect(&m, r, 0, &ColorTransform::IDENTITY);
            self.emit(Command::PopMask);
        }
        if pushed_layer {
            self.emit(Command::PopLayer);
        }
        if pushed_blend {
            self.emit(Command::PopBlend);
        }
    }

    /// A clip's drawing API shape, registered again whenever it changed.
    fn drawing(&mut self, id: NodeId, m: &Matrix, cx: &ColorTransform) {
        let Some(n) = self.p.tree.get_quietly(id) else {
            return;
        };
        let Some(d) = n.script.drawing.as_mut() else {
            return;
        };
        if d.is_empty() {
            return;
        }
        let version = d.version;
        let def = d.shape();
        for dep in def.bitmap_deps.iter() {
            self.bitmap(*dep);
        }
        let Some(backend) = self.p.backend.as_mut() else {
            return;
        };
        let handle = match self.p.drawn.get(&id) {
            Some((v, h)) if *v == version => *h,
            old => {
                if let Some((_, h)) = old {
                    backend.release_shape(*h);
                }
                let h = backend.register_shape(&def, &Lookup { lib: &self.p.library, of: def.id, handles: &self.p.bitmap_handles });
                self.p.drawn.insert(id, (version, h));
                h
            }
        };
        let (sx, sy) = m.axis_scales();
        let bucket = render::bucket_for(sx.max(sy) * 20.0);
        self.emit(Command::DrawShape { shape: handle, bucket, transform: *m, cxform: *cx });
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
                    let smoothed = self.p.smooth_bitmaps.contains(&id);
                    self.emit(Command::DrawBitmap { bitmap: h, transform: *m, cxform: *cx, smoothed });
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
                font = self.p.library.font(sibling(t.id, f)).cloned();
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

    /// A solid rectangle (field twips) through the shared unit square.
    fn rect(&mut self, m: &Matrix, r: geom::Bounds, color: u32, cx: &ColorTransform) {
        if r.x1 <= r.x0 || r.y1 <= r.y0 {
            return;
        }
        let sq = self.p.unit_square.get_or_insert_with(|| {
            let mut d = drawing::Drawing::default();
            d.begin_fill(drawing::solid(0xFFFFFF, 100.0));
            d.move_to(0, 0);
            d.line_to(UNIT, 0);
            d.line_to(UNIT, UNIT);
            d.line_to(0, UNIT);
            d.line_to(0, 0);
            d.end_fill();
            d.shape()
        });
        let sq = sq.clone();
        let u = UNIT as f32;
        let rm = m.mul(&Matrix { a: (r.x1 - r.x0) / u, b: 0.0, c: 0.0, d: (r.y1 - r.y0) / u, tx: r.x0, ty: r.y0 });
        let tint = cx.mul(&ColorTransform::tint((color >> 16) as u8, (color >> 8) as u8, color as u8, 255));
        self.shape(ShapeKey::Own(u32::MAX), &sq, &rm, &tint);
    }

    /// A dynamic or input text field: background, text clipped to the box,
    /// selection, caret and border.
    fn edit_text(&mut self, id: NodeId, m: &Matrix, cx: &ColorTransform) {
        let Some(l) = self.p.field_layout(id) else {
            return;
        };
        let focused = self.p.focused_field() == Some(id);
        let blink = ((self.p.clock_ms / 500.0) as i64) % 2 == 0;
        let Some(t) = self.p.field(id) else {
            return;
        };
        let b = t.bounds;
        let (background, bg, border, bc) = (t.background, t.background_color, t.border, t.border_color);
        let off = t.scroll_offset(&l);
        let hs = t.hscroll * 20.0;
        let ox = b.x0 + text::GUTTER - hs;
        let oy = b.y0 + text::GUTTER - off;
        let inner_h = b.y1 - b.y0 - 2.0 * text::GUTTER;
        let inner_w = b.x1 - b.x0 - 2.0 * text::GUTTER;
        let clip = off > 0.0 || hs > 0.0 || l.text_height > inner_h + 20.0 || l.text_width > inner_w + 20.0;
        let (sb, se) = t.selection();
        let show_sel = focused && t.selectable && sb < se;
        let caret = (focused && t.input && blink && sb == se).then(|| t.caret_rect(&l, se));
        let caret_color = t.format_at(se.saturating_sub(1)).color;
        // Glyphs on lines that can show.
        let (top, bottom) = (b.y0 - 400.0, b.y1 + 400.0);
        let glyphs: Vec<(Rc<library::FontDef>, u16, Matrix, u32)> = l
            .glyphs
            .iter()
            .filter(|g| {
                let y = oy + g.y;
                y > top && y < bottom + g.scale * g.font.em
            })
            .map(|g| {
                let color = if show_sel && g.ch >= sb && g.ch < se { 0xFFFFFF } else { g.color };
                (g.font.clone(), g.index, Matrix { a: g.scale, b: 0.0, c: 0.0, d: g.scale, tx: ox + g.x, ty: oy + g.y }, color)
            })
            .collect();
        let mut sel_rects = Vec::new();
        if show_sel {
            for ln in &l.lines {
                let (a, z) = (sb.max(ln.start), se.min(ln.end.max(ln.start)));
                if a >= z && !(sb <= ln.start && se > ln.end) {
                    continue;
                }
                let x0 = l.char_x.get(a).copied().unwrap_or(0.0);
                let x1 = if se > ln.end { l.char_x.get(ln.end).copied().unwrap_or(x0) + 80.0 } else { l.char_x.get(z).copied().unwrap_or(x0) };
                sel_rects.push(geom::Bounds::new(ox + x0, oy + ln.top, ox + x1, oy + ln.top + ln.height()));
            }
        }
        let rules: Vec<_> = l.rules.iter().map(|&(x, y, w, c)| (geom::Bounds::new(ox + x, oy + y - 10.0, ox + x + w, oy + y + 10.0), c)).collect();

        if background {
            self.rect(m, b, bg, cx);
        }
        if clip {
            let mask = geom::Bounds::new(b.x0 + 20.0, b.y0 + 20.0, b.x1 - 20.0, b.y1 - 20.0);
            self.emit(Command::PushMask);
            self.rect(m, mask, 0, &ColorTransform::IDENTITY);
            self.emit(Command::ActivateMask);
        }
        for r in &sel_rects {
            self.rect(m, *r, 0x000000, cx);
        }
        for (font, index, gm, color) in glyphs {
            if let Some(g) = font.glyphs.get(index as usize) {
                let tint = cx.mul(&ColorTransform::tint((color >> 16) as u8, (color >> 8) as u8, color as u8, 255));
                self.shape(ShapeKey::Glyph(font.id, index), g, &m.mul(&gm), &tint);
            }
        }
        for (r, c) in rules {
            self.rect(m, r, c, cx);
        }
        if let Some((x, y, h)) = caret {
            self.rect(m, geom::Bounds::new(x, y, x + 20.0, y + h), caret_color, cx);
        }
        if clip {
            let mask = geom::Bounds::new(b.x0 + 20.0, b.y0 + 20.0, b.x1 - 20.0, b.y1 - 20.0);
            self.emit(Command::DeactivateMask);
            self.rect(m, mask, 0, &ColorTransform::IDENTITY);
            self.emit(Command::PopMask);
        }
        if border {
            let w = 20.0;
            self.rect(m, geom::Bounds::new(b.x0, b.y0, b.x1, b.y0 + w), bc, cx);
            self.rect(m, geom::Bounds::new(b.x0, b.y1 - w, b.x1, b.y1), bc, cx);
            self.rect(m, geom::Bounds::new(b.x0, b.y0, b.x0 + w, b.y1), bc, cx);
            self.rect(m, geom::Bounds::new(b.x1 - w, b.y0, b.x1, b.y1), bc, cx);
        }
    }

    /// The bitmap's handle, registering it once its pixels are in.
    fn bitmap(&mut self, id: CharacterId) -> Option<BitmapHandle> {
        if let Some(h) = self.p.bitmap_handles.get(&id).copied() {
            // A script changed its pixels since it was last drawn.
            if self.p.stale_bitmaps.remove(&id) {
                if let (Some(img), Some(b)) = (self.p.library.bitmap(id).and_then(|b| b.image()), self.p.backend.as_mut()) {
                    if !b.update_bitmap(h, &img) && self.p.config.plain {
                        return Some(h);
                    }
                }
            }
            return Some(h);
        }
        let b = self.p.library.bitmap(id)?.clone();
        b.request(self.p.config.image_decoder.as_mut());
        let img = b.image()?;
        let h = self.p.backend.as_mut()?.register_bitmap(&img);
        self.p.bitmap_handles.insert(id, h);
        if self.p.one_copy(id) {
            b.uploaded();
        }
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
                let h = backend.register_shape(def, &Lookup { lib: library, of: def.id, handles: bitmap_handles });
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
        Tag::PlaceObject(p) => {
            tl.place(p, version, lib);
            sprite.placed_in_frame = true;
        }
        Tag::RemoveObject { depth, .. } => tl.remove(*depth),
        Tag::Unknown { data, .. } => {
            lib.add_actions(data);
        }
        Tag::ShowFrame => {
            tl.show_frame();
            sprite.placed_in_frame = false;
        }
        Tag::DefineSceneAndFrameLabelData { scenes, .. } => {
            sprite.scenes = scenes.iter().map(|(f, n)| (*f as u16 + 1, n.decode(version).into_owned())).collect();
        }
        Tag::FrameLabel { name, .. } => sprite.labels.push((tl.building_frame(), name.decode(version).into_owned())),
        Tag::DoAction(bytes) => {
            let f = tl.building_frame() as usize;
            if sprite.frame_actions.len() < f {
                sprite.frame_actions.resize(f, Vec::new());
            }
            let r = lib.add_actions(bytes);
            sprite.frame_actions[f - 1].push(r);
            if !sprite.placed_in_frame {
                if sprite.early_actions.len() < f {
                    sprite.early_actions.resize(f, 0);
                }
                sprite.early_actions[f - 1] += 1;
            }
        }
        Tag::StartSound { id, info } => {
            let f = tl.building_frame() as usize;
            if sprite.frame_sounds.len() < f {
                sprite.frame_sounds.resize(f, Vec::new());
            }
            sprite.frame_sounds[f - 1].push((lib.base | *id as u32, info.clone()));
        }
        Tag::SoundStreamHead { format, rate, is_16bit, stereo, .. } => {
            if sprite.stream.is_none() {
                sprite.stream = Some(library::StreamDef {
                    format: *format,
                    rate: *rate,
                    is_16bit: *is_16bit,
                    stereo: *stereo,
                    blocks: Vec::new(),
                });
            }
        }
        Tag::SoundStreamBlock(data) => {
            let f = tl.building_frame();
            if let Some(s) = sprite.stream.as_mut() {
                if s.blocks.last().is_none_or(|b| b.0 < f) {
                    s.blocks.push((f, Rc::from(*data)));
                }
            }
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
        lib.begin_tag(&rec);
        match parse_tag(&rec, version) {
            Ok((Tag::End, _)) => break,
            // Sprites cannot nest definitions of sprites.
            Ok((Tag::DefineSprite { .. }, _)) => {}
            Ok((tag, _)) => frame_tag(lib, &mut sprite, &tag, version),
            Err(e) => lib.errors.push(format!("{} at {} (sprite {id}): {e}", tag_name(rec.code), rec.offset)),
        }
    }
    sprite.timeline.finish();
    sprite
}


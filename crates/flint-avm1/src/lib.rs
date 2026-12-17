//! Flint's AVM1: the AS1/AS2 virtual machine and its built-in objects.
//!
//! Action blocks compile once into instructions (`compile`), run on an
//! explicit frame stack (`interp`, no Rust recursion between script
//! functions), and reach the display list only through `Avm1Host`.

pub mod builtins;
pub mod compile;
pub mod events;
pub mod interp;
pub mod object;
pub mod ops;
pub mod value;

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use flint_heap::{Atom, Atoms, Heap, ObjRef, Shapes};

pub use compile::{Code, FuncDef};
pub use interp::Scope;
pub use object::{Func, Kind, Native, NativeFn, Object, Prop};
pub use value::{AvmStr, Value};

/// An opaque display object id the host hands out (a packed NodeId).
pub type DisplayId = u64;

/// A movie (the root SWF or one loaded later).
pub type SwfId = u32;

/// A range of a movie's action bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockRef {
    pub swf: SwfId,
    pub start: u32,
    pub len: u32,
}

#[derive(Debug, Clone)]
pub enum Avm1Error {
    Timeout,
    RecursionLimit,
    Thrown(Value),
}

pub type Res<T> = Result<T, Avm1Error>;

/// The display object properties (GetProperty indices 0-21).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipProp {
    X = 0,
    Y,
    XScale,
    YScale,
    CurrentFrame,
    TotalFrames,
    Alpha,
    Visible,
    Width,
    Height,
    Rotation,
    Target,
    FramesLoaded,
    Name,
    DropTarget,
    Url,
    HighQuality,
    FocusRect,
    SoundBufTime,
    Quality,
    XMouse,
    YMouse,
}

impl ClipProp {
    pub const ALL: [ClipProp; 22] = [
        ClipProp::X,
        ClipProp::Y,
        ClipProp::XScale,
        ClipProp::YScale,
        ClipProp::CurrentFrame,
        ClipProp::TotalFrames,
        ClipProp::Alpha,
        ClipProp::Visible,
        ClipProp::Width,
        ClipProp::Height,
        ClipProp::Rotation,
        ClipProp::Target,
        ClipProp::FramesLoaded,
        ClipProp::Name,
        ClipProp::DropTarget,
        ClipProp::Url,
        ClipProp::HighQuality,
        ClipProp::FocusRect,
        ClipProp::SoundBufTime,
        ClipProp::Quality,
        ClipProp::XMouse,
        ClipProp::YMouse,
    ];

    pub fn from_index(i: f64) -> Option<ClipProp> {
        if !(0.0..22.0).contains(&i) {
            return None;
        }
        Some(Self::ALL[i as usize])
    }

    pub fn name(self) -> &'static str {
        [
            "_x", "_y", "_xscale", "_yscale", "_currentframe", "_totalframes", "_alpha", "_visible", "_width", "_height",
            "_rotation", "_target", "_framesloaded", "_name", "_droptarget", "_url", "_highquality", "_focusrect",
            "_soundbuftime", "_quality", "_xmouse", "_ymouse",
        ][self as usize]
    }

    /// By name, ignoring case (display properties never respect case).
    pub fn from_name(s: &str) -> Option<ClipProp> {
        if !s.starts_with('_') || s.len() > 14 {
            return None;
        }
        Self::ALL.iter().copied().find(|p| p.name().eq_ignore_ascii_case(s))
    }

    pub fn read_only(self) -> bool {
        matches!(
            self,
            ClipProp::CurrentFrame
                | ClipProp::TotalFrames
                | ClipProp::Target
                | ClipProp::FramesLoaded
                | ClipProp::DropTarget
                | ClipProp::Url
                | ClipProp::XMouse
                | ClipProp::YMouse
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FrameRef {
    /// 1-based.
    Number(u32),
    Label(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayKind {
    Clip,
    Button,
    Text,
    Other,
}

/// One drawing API call (MovieClip.beginFill etc.), coordinates in pixels.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawCmd {
    Clear,
    LineStyle { width: Option<f64>, color: u32, alpha: f64, pixel_hinting: bool, no_scale: Option<String>, caps: Option<String>, joints: Option<String>, miter: f64 },
    BeginFill { color: u32, alpha: f64 },
    BeginGradientFill { radial: bool, colors: Vec<u32>, alphas: Vec<f64>, ratios: Vec<f64>, matrix: [f64; 6], spread: String, interpolation: String, focal: f64 },
    BeginBitmapFill { bitmap: u32, matrix: Option<[f64; 6]>, repeat: bool, smooth: bool },
    EndFill,
    MoveTo(f64, f64),
    LineTo(f64, f64),
    CurveTo(f64, f64, f64, f64),
}

/// The text field properties scripts read and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextProp {
    Text,
    HtmlText,
    Html,
    TextColor,
    TextWidth,
    TextHeight,
    Length,
    Scroll,
    MaxScroll,
    HScroll,
    MaxHScroll,
    BottomScroll,
    Multiline,
    WordWrap,
    Selectable,
    Border,
    BorderColor,
    Background,
    BackgroundColor,
    Password,
    Type,
    MaxChars,
    Restrict,
    Variable,
    AutoSize,
    EmbedFonts,
    CondenseWhite,
}

impl TextProp {
    /// The property a TextField name stands for (`ci`: ignore case).
    pub fn from_name(name: &str, ci: bool) -> Option<TextProp> {
        use TextProp::*;
        const ALL: [(&str, TextProp); 27] = [
            ("text", Text),
            ("htmlText", HtmlText),
            ("html", Html),
            ("textColor", TextColor),
            ("textWidth", TextWidth),
            ("textHeight", TextHeight),
            ("length", Length),
            ("scroll", Scroll),
            ("maxscroll", MaxScroll),
            ("hscroll", HScroll),
            ("maxhscroll", MaxHScroll),
            ("bottomScroll", BottomScroll),
            ("multiline", Multiline),
            ("wordWrap", WordWrap),
            ("selectable", Selectable),
            ("border", Border),
            ("borderColor", BorderColor),
            ("background", Background),
            ("backgroundColor", BackgroundColor),
            ("password", Password),
            ("type", Type),
            ("maxChars", MaxChars),
            ("restrict", Restrict),
            ("variable", Variable),
            ("autoSize", AutoSize),
            ("embedFonts", EmbedFonts),
            ("condenseWhite", CondenseWhite),
        ];
        ALL.iter().find(|(n, _)| if ci { n.eq_ignore_ascii_case(name) } else { *n == name }).map(|(_, p)| *p)
    }

    /// Read-only properties ignore sets.
    pub fn read_only(self) -> bool {
        matches!(self, TextProp::TextWidth | TextProp::TextHeight | TextProp::Length | TextProp::MaxScroll | TextProp::MaxHScroll | TextProp::BottomScroll)
    }
}

/// A TextFormat's fields; `None` means mixed or unset.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextFormatData {
    pub font: Option<String>,
    pub size: Option<f64>,
    pub color: Option<u32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub url: Option<String>,
    pub target: Option<String>,
    pub align: Option<String>,
    pub left_margin: Option<f64>,
    pub right_margin: Option<f64>,
    pub indent: Option<f64>,
    pub leading: Option<f64>,
    pub block_indent: Option<f64>,
    pub bullet: Option<bool>,
    pub letter_spacing: Option<f64>,
    pub kerning: Option<bool>,
    pub tab_stops: Option<Vec<f64>>,
}

/// Sound playback a script starts.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundStart {
    /// The clip whose library holds the sound (attachSound) and that owns
    /// the instance for volume.
    pub owner: Option<DisplayId>,
    pub sound: (SwfId, u16),
    pub offset_s: f64,
    pub loops: u32,
}

/// What a URL load is for.
#[derive(Debug, Clone, PartialEq)]
pub enum LoadKind {
    /// LoadVars / XML: the object gets its text in onData.
    Data(ObjRef),
    /// loadVariables into a clip.
    Variables(DisplayId),
    /// loadMovie into a clip or level (with an optional MovieClipLoader).
    Movie { target: LoadTarget, loader: Option<ObjRef> },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoadTarget {
    Clip(DisplayId),
    Level(i32),
}

/// Which built-in broadcaster a host event goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Broadcaster {
    Key,
    Mouse,
    Stage,
    Selection,
}

/// Work the player hands the VM; `Avm1::pull` turns it into queued actions
/// in the order the player emitted it.
#[derive(Debug, Clone)]
pub enum HostEvent {
    /// A clip was instantiated by a timeline or a button: make its object
    /// and queue its construction (registered class, then `construct` clip
    /// events) ahead of normal actions. `init` blocks (onClipEvent
    /// initialize) are queued the same way.
    Created { clip: DisplayId, init: Vec<BlockRef>, construct: Vec<BlockRef> },
    /// DoInitAction: runs ahead of every normal action.
    InitAction { clip: DisplayId, block: BlockRef },
    /// Frame actions, clip events and button actions.
    Blocks { clip: DisplayId, blocks: Vec<BlockRef>, unload: bool },
    /// A handler method on the clip's object (onEnterFrame, onPress …).
    Method { clip: DisplayId, name: &'static str, args: Vec<Value>, unload: bool },
    /// `broadcastMessage` on Key, Mouse, Stage or Selection.
    Broadcast { to: Broadcaster, name: &'static str, args: Vec<Value> },
}

/// The boundary between the VM and the player (flint-core implements it).
/// Positions and sizes are stage pixels unless named otherwise.
#[allow(unused_variables)]
pub trait Avm1Host {
    /// Events emitted since the last call (frame actions, clip events …).
    fn take_events(&mut self) -> Vec<HostEvent> {
        Vec::new()
    }

    // ---- the tree ----
    fn root_clip(&self) -> DisplayId;
    fn level(&self, n: i32) -> Option<DisplayId> {
        if n == 0 { Some(self.root_clip()) } else { None }
    }
    fn alive(&self, d: DisplayId) -> bool;
    /// Off the display list, though its object may still be around.
    fn removed(&self, d: DisplayId) -> bool {
        !self.alive(d)
    }
    fn parent(&self, d: DisplayId) -> Option<DisplayId>;
    fn child_by_name(&self, d: DisplayId, name: &str, case_sensitive: bool) -> Option<DisplayId>;
    /// Named children, highest depth first.
    fn child_names(&self, d: DisplayId) -> Vec<String> {
        Vec::new()
    }
    fn display_kind(&self, d: DisplayId) -> DisplayKind;
    /// The SWF version of the movie the object came from.
    fn version_of(&self, d: DisplayId) -> u8;
    fn swf_of(&self, d: DisplayId) -> SwfId {
        0
    }
    /// The export name of the object's symbol (for Object.registerClass).
    fn symbol_name(&self, d: DisplayId) -> Option<String> {
        None
    }
    /// `_level0.a.b`.
    fn path(&self, d: DisplayId) -> String;
    /// The level number when `d` is a level root.
    fn level_of(&self, d: DisplayId) -> Option<i32> {
        if d == self.root_clip() { Some(0) } else { None }
    }

    // ---- properties ----
    fn get_clip_prop(&mut self, d: DisplayId, p: ClipProp) -> Value;
    fn set_clip_prop(&mut self, d: DisplayId, p: ClipProp, v: Value);

    // ---- timeline ----
    fn goto(&mut self, d: DisplayId, f: FrameRef, play: bool);
    fn set_playing(&mut self, d: DisplayId, playing: bool);
    /// nextFrame (+1) and prevFrame (-1): move and stop.
    fn step_frame(&mut self, d: DisplayId, delta: i32);
    /// A frame's DoAction blocks (the Call action).
    fn frame_actions(&self, d: DisplayId, f: FrameRef) -> Vec<BlockRef> {
        Vec::new()
    }
    fn frame_loaded(&self, d: DisplayId, f: FrameRef) -> bool {
        true
    }
    fn bytes_loaded(&self, d: DisplayId) -> (f64, f64) {
        (1.0, 1.0)
    }

    // ---- MovieClip methods ----
    fn attach_movie(&mut self, d: DisplayId, symbol: &str, name: &str, depth: i32) -> Option<DisplayId> {
        None
    }
    fn duplicate(&mut self, d: DisplayId, name: &str, depth: i32) -> Option<DisplayId> {
        None
    }
    fn create_empty(&mut self, d: DisplayId, name: &str, depth: i32) -> Option<DisplayId> {
        None
    }
    fn create_text_field(&mut self, d: DisplayId, name: &str, depth: i32, rect: (f64, f64, f64, f64)) -> Option<DisplayId> {
        None
    }
    fn attach_bitmap(&mut self, d: DisplayId, bitmap: u32, depth: i32, smooth: bool) {}
    fn remove_clip(&mut self, d: DisplayId) {}
    fn swap_depths(&mut self, d: DisplayId, depth: Option<i32>, with: Option<DisplayId>) {}
    fn depth(&self, d: DisplayId) -> i32 {
        0
    }
    fn next_highest_depth(&self, d: DisplayId) -> i32 {
        0
    }
    fn instance_at_depth(&self, d: DisplayId, depth: i32) -> Option<DisplayId> {
        None
    }
    fn hit_test_point(&mut self, d: DisplayId, x: f64, y: f64, shape: bool) -> bool {
        false
    }
    fn hit_test_clip(&mut self, d: DisplayId, other: DisplayId) -> bool {
        false
    }
    /// (xmin, ymin, xmax, ymax) in `space`'s coordinates (None: `d`'s own).
    fn bounds(&mut self, d: DisplayId, space: Option<DisplayId>) -> (f64, f64, f64, f64) {
        (0.0, 0.0, 0.0, 0.0)
    }
    /// The clip's matrix `[a, b, c, d, tx, ty]` (tx, ty in px), or with
    /// `world` the one from its coordinates to the stage.
    fn matrix(&mut self, d: DisplayId, world: bool) -> [f64; 6] {
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
    }
    fn set_matrix(&mut self, d: DisplayId, m: [f64; 6]) {}
    fn blend_mode(&self, d: DisplayId) -> flint_swf::BlendMode {
        flint_swf::BlendMode::Normal
    }
    fn set_blend_mode(&mut self, d: DisplayId, mode: flint_swf::BlendMode) {}
    fn local_to_global(&mut self, d: DisplayId, x: f64, y: f64) -> (f64, f64) {
        (x, y)
    }
    fn global_to_local(&mut self, d: DisplayId, x: f64, y: f64) -> (f64, f64) {
        (x, y)
    }
    fn start_drag(&mut self, d: DisplayId, lock_center: bool, rect: Option<(f64, f64, f64, f64)>) {}
    fn stop_drag(&mut self) {}
    fn set_mask(&mut self, d: DisplayId, mask: Option<DisplayId>) {}
    fn draw(&mut self, d: DisplayId, cmd: DrawCmd) {}
    fn set_filters(&mut self, d: DisplayId, filters: Vec<flint_swf::Filter>) {}
    fn set_color_transform(&mut self, d: DisplayId, ct: [f64; 8]) {}
    fn color_transform(&mut self, d: DisplayId) -> [f64; 8] {
        [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0]
    }
    fn set_enabled(&mut self, d: DisplayId, enabled: bool) {}

    // ---- text fields ----
    fn text_get(&mut self, d: DisplayId, p: TextProp) -> Value {
        Value::Undefined
    }
    fn text_set(&mut self, d: DisplayId, p: TextProp, v: Value) {}
    fn text_format(&mut self, d: DisplayId, range: Option<(i32, i32)>, new_format: bool) -> TextFormatData {
        TextFormatData::default()
    }
    fn set_text_format(&mut self, d: DisplayId, range: Option<(i32, i32)>, f: &TextFormatData, new_format: bool) {}
    fn replace_sel(&mut self, d: DisplayId, text: &str) {}
    fn focus(&self) -> Option<DisplayId> {
        None
    }
    fn set_focus(&mut self, d: Option<DisplayId>) -> bool {
        false
    }
    fn selection(&self) -> (i32, i32, i32) {
        (-1, -1, -1)
    }
    fn set_selection(&mut self, begin: i32, end: i32) {}
    fn text_extent(&mut self, f: &TextFormatData, text: &str) -> (f64, f64) {
        (0.0, 0.0)
    }

    // ---- sound ----
    fn sound_lookup(&self, d: Option<DisplayId>, name: &str) -> Option<(SwfId, u16)> {
        None
    }
    fn sound_start(&mut self, s: SoundStart) -> Option<u32> {
        None
    }
    fn sound_stop(&mut self, instance: Option<u32>, sound: Option<(SwfId, u16)>, owner: Option<DisplayId>) {}
    fn stop_all_sounds(&mut self) {}
    fn sound_position(&self, instance: u32) -> Option<f64> {
        None
    }
    fn sound_duration(&self, sound: (SwfId, u16)) -> f64 {
        0.0
    }
    /// Volume (0-100 scale, can exceed) and pan for sounds owned by `owner`
    /// (None: global).
    fn set_sound_transform(&mut self, owner: Option<DisplayId>, volume: f64, pan: f64) {}
    /// The (volume, pan) last set for `owner` (None: global).
    fn sound_transform(&self, owner: Option<DisplayId>) -> (f64, f64) {
        (100.0, 0.0)
    }
    fn load_sound(&mut self, owner: ObjRef, url: &str, streaming: bool) {}
    /// Sound instances that finished since the last call.
    fn finished_sounds(&mut self) -> Vec<u32> {
        Vec::new()
    }

    // ---- input ----
    fn mouse_position(&self) -> (f64, f64) {
        (0.0, 0.0)
    }
    fn key_down(&self, code: u8) -> bool {
        false
    }
    fn last_key(&self) -> (u8, u32) {
        (0, 0)
    }
    fn set_mouse_visible(&mut self, visible: bool) {}
    fn stage_size(&self) -> (f64, f64) {
        (550.0, 400.0)
    }
    fn set_stage(&mut self, prop: &str, v: &str) {}
    fn stage_prop(&self, prop: &str) -> String {
        String::new()
    }

    // ---- time, network, storage ----
    /// getTimer: milliseconds since the movie started (frame-stepped in
    /// bench mode).
    fn now_ms(&mut self) -> f64;
    /// Wall clock, for script timeouts.
    fn wall_ms(&self) -> f64;
    /// Date.now() in ms since the epoch (frame-stepped in bench mode).
    fn date_ms(&mut self) -> f64 {
        0.0
    }
    fn tz_offset_min(&self) -> f64 {
        0.0
    }
    fn random(&mut self) -> f64;
    /// A whole number in 0..max, or 0 when max is not positive.
    fn random_int(&mut self, max: i32) -> i32 {
        if max > 0 { (self.random() * max as f64) as i32 } else { 0 }
    }
    fn navigate(&mut self, url: &str, target: &str) {}
    fn fscommand(&mut self, cmd: &str, args: &str) {}
    fn trace(&mut self, msg: &str) {}
    fn movie_url(&self, swf: SwfId) -> String {
        String::new()
    }
    fn load_url(&mut self, url: &str, method: &str, data: Option<String>, kind: LoadKind) {}
    fn unload_movie(&mut self, target: LoadTarget) {}
    /// Bytes loaded and total of a movie load into `target`, once started.
    fn load_progress(&self, target: LoadTarget) -> Option<(f64, f64)> {
        None
    }
    fn storage_get(&self, key: &str) -> Option<String> {
        None
    }
    fn storage_set(&mut self, key: &str, value: &str) -> bool {
        false
    }
    fn storage_remove(&mut self, key: &str) {}
    fn set_clipboard(&mut self, s: &str) {}
    fn quality(&self) -> String {
        "HIGH".into()
    }
    fn set_quality(&mut self, q: &str) {}

    /// The bytes of an action block.
    fn action_bytes(&self, b: BlockRef) -> Option<Vec<u8>>;
    /// The movie's bytes from a file position to the end of the block or
    /// unknown tag it is in, for code that jumps out of its own block.
    fn movie_bytes(&self, swf: SwfId, at: u32) -> Option<Vec<u8>> {
        None
    }
    /// A new BitmapData (its id) holding a movie's exported bitmap, for
    /// BitmapData.loadBitmap.
    fn library_bitmap(&mut self, swf: SwfId, name: &str) -> Option<u32> {
        None
    }
    fn bitmap_new(&mut self, w: u32, h: u32, transparent: bool, fill: u32) -> Option<u32> {
        None
    }
    fn bitmap_size(&self, id: u32) -> (u32, u32) {
        (0, 0)
    }
    fn bitmap_get(&self, id: u32, x: i32, y: i32) -> u32 {
        0
    }
    fn bitmap_set(&mut self, id: u32, x: i32, y: i32, argb: u32, keep_alpha: bool) {}
    fn bitmap_transparent(&self, id: u32) -> bool {
        true
    }
    fn bitmap_draw(&mut self, id: u32, source: BitmapDrawable, how: DrawHow) {}
    /// The box (x, y, width, height) around the pixels whose ARGB under
    /// `mask` equals `color`, or differs from it when `find` is false.
    fn bitmap_color_bounds(&self, id: u32, mask: u32, color: u32, find: bool) -> (u32, u32, u32, u32) {
        (0, 0, 0, 0)
    }
    fn bitmap_dispose(&mut self, id: u32) {}
    fn bitmap_fill_rect(&mut self, id: u32, rect: (i32, i32, i32, i32), argb: u32) {}
}

/// What BitmapData.draw takes: a display object or another bitmap's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitmapDrawable {
    Display(DisplayId),
    Bitmap(u32),
}

/// BitmapData.draw's other arguments: how the source lands on the bitmap.
#[derive(Debug, Clone, Copy, Default)]
pub struct DrawHow {
    pub matrix: Option<[f64; 6]>,
    /// Four multipliers, then four offsets (red, green, blue, alpha).
    pub color: Option<[f64; 8]>,
    pub blend: flint_swf::BlendMode,
    /// x, y, width, height in the bitmap's pixels.
    pub clip: Option<[f64; 4]>,
}

/// Objects every built-in needs.
#[derive(Debug, Clone, Copy)]
pub struct Protos {
    pub object: ObjRef,
    pub function: ObjRef,
    pub array: ObjRef,
    pub string: ObjRef,
    pub number: ObjRef,
    pub boolean: ObjRef,
    pub date: ObjRef,
    pub error: ObjRef,
    pub movieclip: ObjRef,
    pub button: ObjRef,
    pub textfield: ObjRef,
    pub textformat: ObjRef,
    pub sound: ObjRef,
    pub xml: ObjRef,
    pub xml_node: ObjRef,
    pub load_vars: ObjRef,
    pub shared_object: ObjRef,
    pub color: ObjRef,
    pub bitmap_data: ObjRef,
    pub rectangle: ObjRef,
    pub matrix: ObjRef,
    pub point: ObjRef,
    pub transform: ObjRef,
    pub color_transform: ObjRef,
    pub blur_filter: ObjRef,
    pub context_menu: ObjRef,
    pub context_menu_item: ObjRef,
    pub clip_loader: ObjRef,
    pub local_connection: ObjRef,
}

/// Atoms the VM uses itself.
#[derive(Debug, Clone, Copy)]
pub struct Names {
    pub length: Atom,
    pub prototype: Atom,
    pub proto: Atom,
    pub constructor: Atom,
    pub constructor_: Atom,
    pub to_string: Atom,
    pub value_of: Atom,
    pub this: Atom,
    pub global: Atom,
    pub arguments: Atom,
    pub callee: Atom,
    pub caller: Atom,
    pub super_: Atom,
    pub root: Atom,
    pub parent: Atom,
    pub on_enter_frame: Atom,
    pub on_load: Atom,
    pub on_unload: Atom,
    pub listeners: Atom,
    pub data: Atom,
    pub resolve: Atom,
    pub message: Atom,
    pub name: Atom,
    pub empty: Atom,
}

/// Something to run when the current scripts finish.
pub enum Queued {
    /// A frame's DoAction, a button action or a clip event.
    Block { clip: DisplayId, block: BlockRef, unload: bool },
    /// A method on the clip's object (onEnterFrame, onLoad …).
    Method { clip: DisplayId, name: Atom, args: Vec<Value>, unload: bool },
    /// Call a function with `this`.
    Call { f: Value, this: Value, args: Vec<Value> },
    /// Construct a registered class on a timeline-placed clip.
    Construct { clip: DisplayId, events: Vec<BlockRef> },
}

pub struct Timer {
    pub id: u32,
    pub f: Value,
    pub this: Value,
    pub method: Option<Atom>,
    pub args: Vec<Value>,
    pub interval: f64,
    pub next: f64,
    pub once: bool,
}

pub struct Avm1 {
    pub heap: Heap<Object>,
    pub atoms: Atoms,
    pub shapes: Shapes,
    pub global: ObjRef,
    pub protos: Protos,
    pub names: Names,
    pub(crate) stack: Vec<Value>,
    pub(crate) frames: Vec<interp::Frame>,
    pub(crate) cache: HashMap<BlockRef, Rc<Code>>,
    pub(crate) clip_objects: HashMap<DisplayId, ObjRef>,
    pub queue: VecDeque<Queued>,
    pub construct_queue: VecDeque<Queued>,
    pub timers: Vec<Timer>,
    pub next_timer: u32,
    /// Object.registerClass: export name to constructor.
    pub registered: HashMap<String, ObjRef>,
    /// Built-in broadcasters (Key, Mouse, Stage, Selection).
    pub key: ObjRef,
    pub mouse: ObjRef,
    pub stage: ObjRef,
    pub selection: ObjRef,
    /// SharedObjects by storage key, flushed on page hide.
    pub shared_objects: HashMap<String, ObjRef>,
    /// Version of the code running now (name case rules).
    pub version: u8,
    pub max_recursion: usize,
    pub timeout_ms: f64,
    pub(crate) deadline: f64,
    pub(crate) reentry: u32,
    /// Problems for the host to report (script timeouts …).
    pub errors: Vec<(String, String)>,
    pub empty_pool: Rc<[AvmStr]>,
    /// The pool the last ConstantPool action set: code that sets none
    /// starts with it.
    pub(crate) last_pool: Rc<[AvmStr]>,
    /// Bench mode: deterministic random.
    pub seed: u64,
    /// The latest `return` value from a frame run on behalf of Rust.
    pub(crate) ret: Value,
    /// Sound objects whose instances are playing, by instance id.
    pub sounds: HashMap<u32, ObjRef>,
    pub loaders: Vec<ObjRef>,
    /// Reusable global scope node, avoiding a fresh Rc allocation on every call/block.
    pub(crate) global_scope: Scope,
    /// Reusable empty code block for `in_clip_frame`.
    pub(crate) empty_code: Rc<Code>,
}

pub const DEFAULT_TIMEOUT_MS: f64 = 15_000.0;
pub const DEFAULT_MAX_RECURSION: usize = 256;
/// Most nested Rust re-entries (natives calling scripts calling natives).
pub const MAX_REENTRY: u32 = 64;

impl Avm1 {
    pub fn new() -> Avm1 {
        builtins::create()
    }

    /// Objects the collector must keep: the VM's own roots. The host adds
    /// nothing; clip objects of live display objects are kept here.
    pub fn roots(&self, alive: impl Fn(DisplayId) -> bool) -> Vec<ObjRef> {
        let mut r = vec![self.global, self.key, self.mouse, self.stage, self.selection];
        let p = &self.protos;
        r.extend([
            p.object, p.function, p.array, p.string, p.number, p.boolean, p.date, p.error, p.movieclip, p.button,
            p.textfield, p.textformat, p.sound, p.xml, p.xml_node, p.load_vars, p.shared_object, p.color, p.bitmap_data,
            p.rectangle, p.matrix, p.point, p.transform, p.color_transform, p.blur_filter, p.context_menu, p.context_menu_item, p.clip_loader,
            p.local_connection,
        ]);
        for (d, o) in &self.clip_objects {
            if alive(*d) {
                r.push(*o);
            }
        }
        let push_v = |v: &Value, r: &mut Vec<ObjRef>| {
            if let Value::Object(o) = v {
                r.push(*o);
            }
        };
        for v in &self.stack {
            push_v(v, &mut r);
        }
        for f in &self.frames {
            f.trace(&mut r);
        }
        for q in self.queue.iter().chain(self.construct_queue.iter()) {
            match q {
                Queued::Method { args, .. } => args.iter().for_each(|a| push_v(a, &mut r)),
                Queued::Call { f, this, args } => {
                    push_v(f, &mut r);
                    push_v(this, &mut r);
                    args.iter().for_each(|a| push_v(a, &mut r));
                }
                _ => {}
            }
        }
        for t in &self.timers {
            push_v(&t.f, &mut r);
            push_v(&t.this, &mut r);
            t.args.iter().for_each(|a| push_v(a, &mut r));
        }
        r.extend(self.registered.values().copied());
        r.extend(self.shared_objects.values().copied());
        r.extend(self.sounds.values().copied());
        r.extend(self.loaders.iter().copied());
        push_v(&self.ret, &mut r);
        r
    }

    /// Collects garbage if the heap has grown enough. Clip objects of dead
    /// display objects are dropped from the map first.
    pub fn maybe_collect(&mut self, alive: impl Fn(DisplayId) -> bool) {
        if !self.heap.should_collect() {
            return;
        }
        self.clip_objects.retain(|d, _| alive(*d));
        let roots = self.roots(&alive);
        self.heap.collect(&roots);
    }

    pub fn intern(&mut self, s: &str) -> Atom {
        self.atoms.intern(s)
    }

    pub fn atom_str(&self, a: Atom) -> AvmStr {
        self.atoms.rc(a).clone()
    }

    /// Case-insensitive names (SWF 6 and older).
    #[inline]
    pub fn ci(&self) -> bool {
        self.version <= 6
    }

    /// Every built-in global, prototype, namespace and native clip property
    /// name reachable from a freshly created AVM1 VM.
    pub fn builtin_names() -> Vec<String> {
        let avm = Avm1::new();
        let mut seen = std::collections::HashSet::new();
        let mut names = std::collections::BTreeSet::new();
        let mut work = avm.roots(|_| false);
        while let Some(r) = work.pop() {
            if !seen.insert(r) {
                continue;
            }
            let Some(o) = avm.heap.try_get(r) else {
                continue;
            };
            if let Some(p) = o.proto {
                work.push(p);
            }
            for (atom, slot) in o.props.entries(&avm.shapes) {
                names.insert(avm.atoms.str(atom).to_string());
                if let Some(prop) = o.props.slot(slot) {
                    if let Value::Object(child) = prop.value {
                        work.push(child);
                    }
                    if let Some(acc) = &prop.accessor {
                        if let Value::Object(g) = acc.0 {
                            work.push(g);
                        }
                        if let Value::Object(s) = acc.1 {
                            work.push(s);
                        }
                    }
                }
            }
        }
        for p in ClipProp::ALL {
            names.insert(p.name().to_string());
        }
        for special in [
            "this", "super", "_root", "_parent", "_level0", "_global", "arguments", "callee", "caller", "length",
            "prototype", "__proto__", "constructor", "__constructor__",
        ] {
            names.insert(special.to_string());
        }
        names.into_iter().collect()
    }
}

impl Default for Avm1 {
    fn default() -> Self {
        Avm1::new()
    }
}

//! The character library: every definition tag of a movie, turned into owned
//! definitions the display tree and the renderer use.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use flint_swf::{
    ButtonRecord, FillStyle, LineStyle, Rgba, ShapeRecord, ShapeStyles, SoundInfo, Tag, TextLayout, TextRecord,
    TagRecord,
};

use crate::bitmap::BitmapSource;
use crate::geom::{Bounds, ColorTransform, Matrix};
use crate::morph::MorphCache;
use crate::timeline::Timeline;

/// A character: its SWF's number (0 is the main movie) in the high half, its
/// id in that SWF in the low one.
pub type CharacterId = u32;

/// The character another definition of the same SWF refers to by `id`.
pub fn sibling(of: CharacterId, id: u16) -> CharacterId {
    (of & 0xFFFF_0000) | id as u32
}

/// The SWF number BitmapData objects and other things scripts make file
/// their characters under.
pub const SCRIPT_SWF: CharacterId = 0xFFFF_0000;

/// AVM1 action bytes, by position in the uncompressed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActionRef {
    pub start: u32,
    pub len: u32,
}

/// One edge of a path, in absolute twips.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathEdge {
    Line { x: i32, y: i32 },
    Curve { cx: i32, cy: i32, x: i32, y: i32 },
}

impl PathEdge {
    pub fn end(&self) -> (i32, i32) {
        match *self {
            PathEdge::Line { x, y } | PathEdge::Curve { x, y, .. } => (x, y),
        }
    }
}

/// A run of edges between two style changes. Style indices are 1-based into
/// the shape's flattened `fills` and `lines`; 0 is none.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapePath {
    pub fill0: u32,
    pub fill1: u32,
    pub line: u32,
    pub start: (i32, i32),
    pub edges: Vec<PathEdge>,
}

/// Styles added by one StateNewStyles record (or the shape's own lists):
/// fills in `fills`, then strokes in `lines`, drawn above earlier layers.
/// Ranges are 0-based into the flattened lists.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleLayer {
    pub fills: std::ops::Range<u32>,
    pub lines: std::ops::Range<u32>,
}

/// A shape ready to tessellate: styles flattened across StateNewStyles
/// records and edges in absolute coordinates.
#[derive(Debug, Clone)]
pub struct ShapeDef {
    pub id: CharacterId,
    /// Stroked bounds, twips.
    pub bounds: Bounds,
    /// Bounds without stroke widths (DefineShape4 / DefineMorphShape2), else
    /// the same as `bounds`.
    pub edge_bounds: Bounds,
    /// DefineShape4 flags (`flint_swf::tags::shape::SHAPE_FLAG_*`).
    pub flags: u8,
    pub fills: Rc<[FillStyle]>,
    pub lines: Rc<[LineStyle]>,
    pub layers: Rc<[StyleLayer]>,
    pub paths: Rc<[ShapePath]>,
    /// Bitmap characters its fills use.
    pub bitmap_deps: Rc<[CharacterId]>,
}

impl ShapeDef {
    /// Builds a shape from SWF records. `styles` is the shape's first style
    /// list; StateNewStyles records append theirs as new layers.
    pub fn from_records(
        id: CharacterId,
        bounds: Bounds,
        edge_bounds: Option<Bounds>,
        flags: u8,
        styles: &ShapeStyles,
        records: &[ShapeRecord],
    ) -> ShapeDef {
        let mut fills: Vec<FillStyle> = styles.fills.clone();
        let mut lines: Vec<LineStyle> = styles.lines.clone();
        let mut layers = Vec::new();
        let (mut fill_base, mut line_base) = (0u32, 0u32);
        let (mut r0, mut r1, mut rl) = (0u32, 0u32, 0u32);
        let mut pos = (0i32, 0i32);
        let mut paths: Vec<ShapePath> = Vec::new();
        let mut cur = ShapePath { fill0: 0, fill1: 0, line: 0, start: pos, edges: Vec::new() };

        fn flush(paths: &mut Vec<ShapePath>, cur: &mut ShapePath) {
            if !cur.edges.is_empty() && (cur.fill0 | cur.fill1 | cur.line) != 0 {
                paths.push(std::mem::replace(
                    cur,
                    ShapePath { fill0: 0, fill1: 0, line: 0, start: (0, 0), edges: Vec::new() },
                ));
            } else {
                cur.edges.clear();
            }
        }

        for rec in records {
            match rec {
                ShapeRecord::StyleChange { move_to, fill0, fill1, line, new_styles } => {
                    flush(&mut paths, &mut cur);
                    if let Some(ns) = new_styles {
                        layers.push(StyleLayer {
                            fills: fill_base..fills.len() as u32,
                            lines: line_base..lines.len() as u32,
                        });
                        fill_base = fills.len() as u32;
                        line_base = lines.len() as u32;
                        fills.extend(ns.fills.iter().cloned());
                        lines.extend(ns.lines.iter().cloned());
                    }
                    // Like Flash (and Ruffle), selected style indices carry over a
                    // StateNewStyles record and then point into the new lists.
                    if let Some(v) = fill0 {
                        r0 = *v;
                    }
                    if let Some(v) = fill1 {
                        r1 = *v;
                    }
                    if let Some(v) = line {
                        rl = *v;
                    }
                    let fill_count = fills.len() as u32 - fill_base;
                    let line_count = lines.len() as u32 - line_base;
                    let resolve = |v: u32, base: u32, count: u32| if v == 0 || v > count { 0 } else { base + v };
                    let f0 = resolve(r0, fill_base, fill_count);
                    let f1 = resolve(r1, fill_base, fill_count);
                    let ln = resolve(rl, line_base, line_count);
                    if let Some(m) = move_to {
                        pos = *m;
                    }
                    cur.fill0 = f0;
                    cur.fill1 = f1;
                    cur.line = ln;
                    cur.start = pos;
                }
                ShapeRecord::StraightEdge { dx, dy } => {
                    pos = (pos.0.wrapping_add(*dx), pos.1.wrapping_add(*dy));
                    cur.edges.push(PathEdge::Line { x: pos.0, y: pos.1 });
                }
                ShapeRecord::CurvedEdge { cx, cy, ax, ay } => {
                    let c = (pos.0.wrapping_add(*cx), pos.1.wrapping_add(*cy));
                    pos = (c.0.wrapping_add(*ax), c.1.wrapping_add(*ay));
                    cur.edges.push(PathEdge::Curve { cx: c.0, cy: c.1, x: pos.0, y: pos.1 });
                }
            }
        }
        flush(&mut paths, &mut cur);
        layers.push(StyleLayer { fills: fill_base..fills.len() as u32, lines: line_base..lines.len() as u32 });

        let mut deps: Vec<CharacterId> = Vec::new();
        let shape = id;
        let mut note = |f: &FillStyle| {
            if let FillStyle::Bitmap { id, .. } = f {
                let dep = sibling(shape, *id);
                if *id != 0xffff && !deps.contains(&dep) {
                    deps.push(dep);
                }
            }
        };
        fills.iter().for_each(&mut note);
        lines.iter().filter_map(|l| l.fill.as_ref()).for_each(&mut note);

        let bounds = if bounds.is_empty() { path_bounds(&paths) } else { bounds };
        ShapeDef {
            id,
            bounds,
            edge_bounds: edge_bounds.unwrap_or(bounds),
            flags,
            fills: fills.into(),
            lines: lines.into(),
            layers: layers.into(),
            paths: paths.into(),
            bitmap_deps: deps.into(),
        }
    }
}

/// The box around every point of the paths (control points included).
pub fn path_bounds(paths: &[ShapePath]) -> Bounds {
    let mut b = Bounds::EMPTY;
    for p in paths {
        b.add_point(p.start.0 as f32, p.start.1 as f32);
        for e in &p.edges {
            if let PathEdge::Curve { cx, cy, .. } = e {
                b.add_point(*cx as f32, *cy as f32);
            }
            let (x, y) = e.end();
            b.add_point(x as f32, y as f32);
        }
    }
    b
}

/// DefineMorphShape 1 and 2, kept as records; `morph::morph_at` blends them.
#[derive(Debug)]
pub struct MorphDef {
    pub id: CharacterId,
    pub start_bounds: Bounds,
    pub end_bounds: Bounds,
    pub start_edge_bounds: Bounds,
    pub end_edge_bounds: Bounds,
    pub flags: u8,
    pub fills: Vec<(FillStyle, FillStyle)>,
    pub lines: Vec<(LineStyle, LineStyle)>,
    pub start: Vec<ShapeRecord>,
    pub end: Vec<ShapeRecord>,
    pub cache: RefCell<MorphCache>,
}

/// One sprite: its timeline, frame labels and per-frame actions.
#[derive(Debug, Default, Clone)]
pub struct SpriteDef {
    pub id: CharacterId,
    pub frame_count: u16,
    pub timeline: Timeline,
    pub labels: Vec<(u16, String)>,
    /// (first frame, name).
    pub scenes: Vec<(u16, String)>,
    /// Index 0 is frame 1.
    pub frame_actions: Vec<Vec<ActionRef>>,
    /// How many of each frame's DoAction blocks came before any
    /// PlaceObject in that frame: they queue ahead of the frame's new
    /// clips' events, as tag order has it (index 0 is frame 1).
    pub early_actions: Vec<u16>,
    /// While building: the current frame has had a PlaceObject.
    pub placed_in_frame: bool,
    /// StartSound tags by frame (index 0 is frame 1).
    pub frame_sounds: Vec<Vec<(CharacterId, SoundInfo)>>,
    /// The timeline's sound stream (SoundStreamHead and its blocks).
    pub stream: Option<StreamDef>,
}

/// A timeline's sound stream as read.
#[derive(Debug, Clone)]
pub struct StreamDef {
    /// SWF format, rate, 16-bit and stereo fields.
    pub format: u8,
    pub rate: u8,
    pub is_16bit: bool,
    pub stereo: bool,
    /// (frame, SoundStreamBlock body), in frame order.
    pub blocks: Vec<(u16, Rc<[u8]>)>,
}

impl StreamDef {
    pub fn has_block(&self, frame: u16) -> bool {
        self.blocks.binary_search_by_key(&frame, |b| b.0).is_ok()
    }
}

/// DefineText 1 and 2.
#[derive(Debug, Clone)]
pub struct TextDef {
    pub id: CharacterId,
    pub version: u8,
    pub bounds: Bounds,
    pub matrix: Matrix,
    pub records: Vec<TextRecord>,
}

/// DefineFont 1 to 4 with DefineFontInfo merged in. Glyphs are shapes with
/// one white fill; `em` is the glyph units per EM (1024, or 20480 for
/// DefineFont3).
#[derive(Debug, Clone)]
pub struct FontDef {
    pub id: CharacterId,
    pub version: u8,
    pub name: String,
    pub flags: u8,
    pub em: f32,
    pub glyphs: Vec<Rc<ShapeDef>>,
    pub codes: Vec<u16>,
    pub advances: Vec<i16>,
    pub ascent: Option<i16>,
    pub descent: Option<i16>,
    pub leading: Option<i16>,
    pub kerning: Vec<(u16, u16, i16)>,
}

#[derive(Debug, Clone)]
pub struct ButtonDef {
    pub id: CharacterId,
    pub track_as_menu: bool,
    pub records: Vec<ButtonRecord>,
    /// (BUTTONCONDACTION condition bits, actions).
    pub actions: Vec<(u16, ActionRef)>,
    /// DefineButtonCxform (DefineButton 1 only).
    pub cxform: Option<ColorTransform>,
    pub sounds: [Option<(u16, SoundInfo)>; 4],
}

#[derive(Debug, Clone)]
pub struct EditTextDef {
    pub id: CharacterId,
    pub bounds: Bounds,
    pub flags: u16,
    pub font_id: Option<CharacterId>,
    pub font_class: Option<String>,
    pub height: Option<u16>,
    pub color: Option<Rgba>,
    pub max_length: Option<u16>,
    pub layout: Option<TextLayout>,
    pub variable_name: String,
    pub initial_text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SoundDef {
    pub id: CharacterId,
    pub format: u8,
    pub rate: u8,
    pub is_16bit: bool,
    pub stereo: bool,
    pub sample_count: u32,
    pub data: Rc<[u8]>,
}

#[derive(Debug, Clone)]
pub struct VideoDef {
    pub id: CharacterId,
    pub frames: u16,
    pub width: u16,
    pub height: u16,
    pub deblocking: u8,
    pub smoothing: bool,
    pub codec: u8,
}

#[derive(Debug, Clone)]
pub enum Character {
    Shape(Rc<ShapeDef>),
    Morph(Rc<MorphDef>),
    Bitmap(Rc<BitmapSource>),
    Sprite(Rc<SpriteDef>),
    Text(Rc<TextDef>),
    Font(Rc<FontDef>),
    Button(Rc<ButtonDef>),
    EditText(Rc<EditTextDef>),
    Sound(Rc<SoundDef>),
    Video(Rc<VideoDef>),
    Binary(Rc<[u8]>),
}

#[derive(Debug, Default)]
pub struct Library {
    /// The SWF whose tags are being read, as the high half of a character.
    pub base: CharacterId,
    chars: HashMap<CharacterId, Character>,
    exports: HashMap<CharacterId, HashMap<String, CharacterId>>,
    export_names: HashMap<CharacterId, String>,
    /// SymbolClass names (AS3), for plan 4.
    pub classes: HashMap<CharacterId, String>,
    /// DefineScalingGrid rectangles, for plan 5.
    pub scaling_grids: HashMap<CharacterId, Bounds>,
    pub jpeg_tables: Option<Rc<[u8]>>,
    /// Every AVM1 action block and unknown tag (obfuscators hide code in
    /// them), end to end, and where each starts: movie and file position to (start in
    /// `action_data`, length).
    action_data: Vec<u8>,
    action_spans: BTreeMap<(CharacterId, u32), (u32, u32)>,
    /// The tag being read: address of its bytes, length, file position.
    reading: (usize, usize, u32),
    /// Definition tags that failed to parse: (tag name, offset, error).
    pub errors: Vec<String>,
    /// Fonts with glyphs, by lower-case name.
    font_names: HashMap<String, Vec<CharacterId>>,
}

impl Library {
    pub fn get(&self, id: CharacterId) -> Option<&Character> {
        self.chars.get(&id)
    }

    /// Embedded fonts (with glyphs) named `name`, any case.
    pub fn fonts_named(&self, name: &str) -> impl Iterator<Item = &Rc<FontDef>> + '_ {
        self.font_names
            .get(&name.to_lowercase())
            .into_iter()
            .flatten()
            .filter_map(|id| self.font(*id))
    }

    fn index_font(&mut self, id: CharacterId) {
        let Some(Character::Font(f)) = self.chars.get(&id) else {
            return;
        };
        if f.glyphs.is_empty() {
            return;
        }
        let key = f.name.trim_end_matches('\0').to_lowercase();
        for v in self.font_names.values_mut() {
            v.retain(|x| *x != id);
        }
        let v = self.font_names.entry(key).or_default();
        v.push(id);
    }

    pub fn exported(&self, name: &str) -> Option<CharacterId> {
        self.exports.get(&self.base)?.get(name).copied()
    }

    /// Export lookup ignoring case (SWF 6 and older).
    pub fn exported_ci(&self, name: &str) -> Option<CharacterId> {
        self.exports.get(&self.base)?.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| *v)
    }

    /// The name a character was exported under.
    pub fn export_name(&self, id: CharacterId) -> Option<&str> {
        self.export_names.get(&id).map(String::as_str)
    }

    pub fn ids(&self) -> impl Iterator<Item = CharacterId> + '_ {
        self.chars.keys().copied()
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn insert(&mut self, id: CharacterId, c: Character) {
        self.chars.insert(id, c);
    }

    /// Temporarily take a streaming root timeline while its new tags
    /// register other definitions in this same library.
    #[cfg(feature = "avm2")]
    pub(crate) fn take_sprite(&mut self, id: CharacterId) -> Option<Rc<SpriteDef>> {
        if !matches!(self.get(id), Some(Character::Sprite(_))) {
            return None;
        }
        match self.chars.remove(&id) {
            Some(Character::Sprite(s)) => Some(s),
            _ => None,
        }
    }

    pub fn remove(&mut self, id: CharacterId) {
        self.chars.remove(&id);
    }

    pub fn add_actions(&mut self, bytes: &[u8]) -> ActionRef {
        let len = bytes.len() as u32;
        let (base, size, at) = self.reading;
        let off = (bytes.as_ptr() as usize).wrapping_sub(base);
        // Tags borrow their bytes from the record being read.
        let start = if off <= size { at + off as u32 } else { u32::MAX / 2 + self.action_data.len() as u32 };
        self.action_spans.insert((self.base, start), (self.action_data.len() as u32, len));
        self.action_data.extend_from_slice(bytes);
        ActionRef { start, len }
    }

    /// Names the tag whose definitions and actions come next.
    pub fn begin_tag(&mut self, rec: &TagRecord) {
        self.reading = (rec.data.as_ptr() as usize, rec.data.len(), rec.data_offset() as u32);
    }

    /// Bytes from a file position to the end of the block they are in.
    pub fn movie_bytes(&self, at: u32) -> Option<&[u8]> {
        let ((_, start), (data, len)) = self.action_spans.range((self.base, 0)..=(self.base, at)).next_back()?;
        let skip = at - start;
        // An empty block is at its own start, all the same.
        if skip > 0 && skip >= *len {
            return None;
        }
        self.action_data.get((data + skip) as usize..(data + len) as usize)
    }

    pub fn actions(&self, r: ActionRef) -> &[u8] {
        self.movie_bytes(r.start).and_then(|b| b.get(..r.len as usize)).unwrap_or(&[])
    }

    pub fn bitmap(&self, id: CharacterId) -> Option<&Rc<BitmapSource>> {
        match self.chars.get(&id) {
            Some(Character::Bitmap(b)) => Some(b),
            _ => None,
        }
    }

    pub fn font(&self, id: CharacterId) -> Option<&Rc<FontDef>> {
        match self.chars.get(&id) {
            Some(Character::Font(f)) => Some(f),
            _ => None,
        }
    }

/// Library definition tags ingested by `Library::define`.
pub const SUPPORTED_LIBRARY_TAGS: &[&str] = &[
    "DefineShape",
    "DefineShape2",
    "DefineShape3",
    "DefineShape4",
    "DefineMorphShape",
    "DefineMorphShape2",
    "JPEGTables",
    "DefineBits",
    "DefineBitsJPEG2",
    "DefineBitsJPEG3",
    "DefineBitsJPEG4",
    "DefineBitsLossless",
    "DefineBitsLossless2",
    "DefineFont",
    "DefineFont2",
    "DefineFont3",
    "DefineFont4",
    "DefineFontInfo",
    "DefineFontInfo2",
    "DefineText",
    "DefineText2",
    "DefineEditText",
    "DefineButton",
    "DefineButton2",
    "DefineButtonCxform",
    "DefineButtonSound",
    "DefineSound",
    "DefineBinaryData",
    "ExportAssets",
    "SymbolClass",
    "DefineScalingGrid",
];

/// Bitmap kinds decoded by `Library::define` and `BitmapSource`.
pub const SUPPORTED_BITMAP_KINDS: &[&str] = &[
    "DefineBits (JPEG + JPEGTables)",
    "DefineBitsJPEG2 JPEG",
    "DefineBitsJPEG2 PNG",
    "DefineBitsJPEG2 GIF",
    "DefineBitsJPEG3 JPEG + alpha",
    "DefineBitsJPEG3 PNG + alpha",
    "DefineBitsJPEG3 GIF + alpha",
    "DefineBitsJPEG4 JPEG + alpha",
    "DefineBitsLossless 8-bit palette",
    "DefineBitsLossless 15-bit RGB",
    "DefineBitsLossless 32-bit",
    "DefineBitsLossless2 8-bit palette",
    "DefineBitsLossless2 32-bit",
];

    /// Takes in one definition or library tag. Returns false for tags that
    /// are not the library's (frame, display list and sound-stream tags).
    /// DefineSprite is handled by the caller, which builds its timeline.
    pub fn define(&mut self, tag: &Tag, version: u8) -> bool {
        let base = self.base;
        let at = |id: u16| base | id as u32;
        match tag {
            Tag::DefineShape(s) => {
                let id = at(s.id);
                let def = ShapeDef::from_records(
                    id,
                    Bounds::from_swf(&s.bounds),
                    s.edge_bounds.as_ref().map(Bounds::from_swf),
                    s.flags,
                    &s.styles,
                    &s.records,
                );
                self.chars.insert(id, Character::Shape(Rc::new(def)));
            }
            Tag::DefineMorphShape(m) => {
                let id = at(m.id);
                let def = MorphDef {
                    id,
                    start_bounds: Bounds::from_swf(&m.start_bounds),
                    end_bounds: Bounds::from_swf(&m.end_bounds),
                    start_edge_bounds: Bounds::from_swf(m.start_edge_bounds.as_ref().unwrap_or(&m.start_bounds)),
                    end_edge_bounds: Bounds::from_swf(m.end_edge_bounds.as_ref().unwrap_or(&m.end_bounds)),
                    flags: m.flags,
                    fills: m.fills.clone(),
                    lines: m.lines.clone(),
                    start: m.start.clone(),
                    end: m.end.clone(),
                    cache: RefCell::new(MorphCache::default()),
                };
                self.chars.insert(id, Character::Morph(Rc::new(def)));
            }
            Tag::JpegTables(t) => {
                // Only the first JPEGTables counts; empty ones are ignored.
                if self.jpeg_tables.is_none() && !t.is_empty() {
                    self.jpeg_tables = Some(Rc::from(*t));
                }
            }
            Tag::DefineBits { id, jpeg } => {
                let id = at(*id);
                let tables = self.jpeg_tables.clone();
                let src = BitmapSource::jpeg(id, crate::bitmap::glue_tables(jpeg, tables.as_deref()), None);
                self.chars.insert(id, Character::Bitmap(Rc::new(src)));
            }
            Tag::DefineBitsJpeg2 { id, data } => {
                let id = at(*id);
                let src = BitmapSource::jpeg(id, data.to_vec(), None);
                self.chars.insert(id, Character::Bitmap(Rc::new(src)));
            }
            Tag::DefineBitsJpeg3 { id, data, alpha_zlib, .. } => {
                let id = at(*id);
                let alpha = if alpha_zlib.is_empty() { None } else { Some(alpha_zlib.to_vec()) };
                let src = BitmapSource::jpeg(id, data.to_vec(), alpha);
                self.chars.insert(id, Character::Bitmap(Rc::new(src)));
            }
            Tag::DefineBitsLossless { version, id, format, width, height, palette_size, zlib_data } => {
                let id = at(*id);
                let src = BitmapSource::lossless(
                    id,
                    *version,
                    *format,
                    *width,
                    *height,
                    palette_size.unwrap_or(0),
                    zlib_data.to_vec(),
                );
                self.chars.insert(id, Character::Bitmap(Rc::new(src)));
            }
            Tag::DefineFont(f) => {
                let white = ShapeStyles {
                    fills: vec![FillStyle::Solid(Rgba { r: 255, g: 255, b: 255, a: 255 })],
                    lines: Vec::new(),
                };
                let glyphs = f
                    .glyphs
                    .iter()
                    .map(|g| {
                        Rc::new(ShapeDef::from_records(
                            0,
                            g.bounds.as_ref().map(Bounds::from_swf).unwrap_or(Bounds::EMPTY),
                            None,
                            0,
                            &white,
                            &g.records,
                        ))
                    })
                    .collect();
                let id = at(f.id);
                let def = FontDef {
                    id,
                    version: f.version,
                    name: f.name.map(|n| n.decode(version).into_owned()).unwrap_or_default(),
                    flags: f.flags,
                    em: if f.version == 3 { 1024.0 * 20.0 } else { 1024.0 },
                    glyphs,
                    codes: f.glyphs.iter().map(|g| g.code).collect(),
                    advances: f.glyphs.iter().map(|g| g.advance.unwrap_or(0)).collect(),
                    ascent: f.ascent,
                    descent: f.descent,
                    leading: f.leading,
                    kerning: f.kerning.clone(),
                };
                self.chars.insert(id, Character::Font(Rc::new(def)));
                self.index_font(id);
            }
            Tag::DefineFontInfo { id, name, flags, codes, .. } => {
                let id = at(*id);
                if let Some(Character::Font(f)) = self.chars.get_mut(&id) {
                    let f = Rc::make_mut(f);
                    f.name = name.decode(version).into_owned();
                    f.flags |= flags & 0x06;
                    f.codes = codes.clone();
                }
                self.index_font(id);
            }
            Tag::DefineText(t) => {
                let id = at(t.id);
                let def = TextDef {
                    id,
                    version: t.version,
                    bounds: Bounds::from_swf(&t.bounds),
                    matrix: Matrix::from_swf(&t.matrix),
                    records: t.records.clone(),
                };
                self.chars.insert(id, Character::Text(Rc::new(def)));
            }
            Tag::DefineEditText(e) => {
                let id = at(e.id);
                let def = EditTextDef {
                    id,
                    bounds: Bounds::from_swf(&e.bounds),
                    flags: e.flags,
                    font_id: e.font_id.map(|f| sibling(id, f)),
                    font_class: e.font_class.map(|s| s.decode(version).into_owned()),
                    height: e.height,
                    color: e.color,
                    max_length: e.max_length,
                    layout: e.layout,
                    variable_name: e.variable_name.decode(version).into_owned(),
                    initial_text: e.initial_text.map(|s| s.decode(version).into_owned()),
                };
                self.chars.insert(id, Character::EditText(Rc::new(def)));
            }
            Tag::DefineButton(b) => {
                let actions = b.actions.iter().map(|a| (a.conditions, self.add_actions(a.actions))).collect();
                let id = at(b.id);
                let def = ButtonDef {
                    id,
                    track_as_menu: b.track_as_menu,
                    records: b.records.clone(),
                    actions,
                    cxform: None,
                    sounds: Default::default(),
                };
                self.chars.insert(id, Character::Button(Rc::new(def)));
            }
            Tag::DefineButtonCxform { id, transform } => {
                if let Some(Character::Button(b)) = self.chars.get_mut(&at(*id)) {
                    Rc::make_mut(b).cxform = Some(ColorTransform::from_swf(transform));
                }
            }
            Tag::DefineButtonSound { id, sounds } => {
                if let Some(Character::Button(b)) = self.chars.get_mut(&at(*id)) {
                    Rc::make_mut(b).sounds = sounds.clone();
                }
            }
            Tag::DefineSound { id, format, rate, is_16bit, stereo, sample_count, data } => {
                let id = at(*id);
                let def = SoundDef {
                    id,
                    format: *format,
                    rate: *rate,
                    is_16bit: *is_16bit,
                    stereo: *stereo,
                    sample_count: *sample_count,
                    data: Rc::from(*data),
                };
                self.chars.insert(id, Character::Sound(Rc::new(def)));
            }
            Tag::DefineVideoStream { id, frames, width, height, deblocking, smoothing, codec } => {
                let id = at(*id);
                let def = VideoDef {
                    id,
                    frames: *frames,
                    width: *width,
                    height: *height,
                    deblocking: *deblocking,
                    smoothing: *smoothing,
                    codec: *codec,
                };
                self.chars.insert(id, Character::Video(Rc::new(def)));
            }
            Tag::DefineBinaryData { id, data } => {
                self.chars.insert(at(*id), Character::Binary(Rc::from(*data)));
            }
            Tag::ExportAssets(list) => {
                for (id, name) in list {
                    let n = name.decode(version).into_owned();
                    self.export_names.entry(at(*id)).or_insert_with(|| n.clone());
                    self.exports.entry(base).or_default().insert(n, at(*id));
                }
            }
            Tag::SymbolClass(list) => {
                for (id, name) in list {
                    self.classes.insert(at(*id), name.decode(version).into_owned());
                }
            }
            Tag::DefineScalingGrid { id, rect } => {
                self.scaling_grids.insert(at(*id), Bounds::from_swf(rect));
            }
            _ => return false,
        }
        true
    }
}

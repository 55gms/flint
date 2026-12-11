//! Walks one SWF (and the SWFs nested in it) into a `GameCensus`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use flint_swf::abc::{AbcFile, Multiname, NS_PACKAGE};
use flint_swf::tags::shape::{FillStyle, LineStyle, ShapeRecord, ShapeStyles};
use flint_swf::tags::text::{EDIT_HTML, EDIT_USE_OUTLINES};
use flint_swf::{
    Action, Compression, Filter, Op, PushValue, StreamDecoder, Tag, TagRecord,
    action_name, decode_actions, decode_ops, op_name, parse_abc, parse_tag, tag_name,
    tag_records,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Unconsumed {
    pub tag: String,
    pub offset: usize,
    pub left: isize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameCensus {
    pub id: String,
    pub player: String,
    pub swf_version: u8,
    pub avm: String,
    pub bytes: usize,
    pub compression: String,
    pub stage: [f32; 2],
    pub frame_rate: f32,
    pub tags: BTreeMap<String, u32>,
    pub avm1_actions: BTreeMap<String, u32>,
    pub avm1_names: BTreeMap<String, u32>,
    pub avm2_ops: BTreeMap<String, u32>,
    pub avm2_classes: BTreeMap<String, u32>,
    pub avm2_members: BTreeMap<String, u32>,
    pub fills: BTreeMap<String, u32>,
    pub filters: BTreeMap<String, u32>,
    pub blend_modes: BTreeMap<String, u32>,
    pub bitmap_kinds: BTreeMap<String, u32>,
    pub sound_formats: BTreeMap<String, u32>,
    pub stream_formats: BTreeMap<String, u32>,
    pub video_codecs: BTreeMap<String, u32>,
    pub device_fonts: BTreeSet<String>,
    pub external_swfs: BTreeSet<String>,
    pub nested: Vec<GameCensus>,
    pub errors: Vec<String>,
    pub unconsumed: Vec<Unconsumed>,
}

fn inc(map: &mut BTreeMap<String, u32>, key: impl Into<String>) {
    *map.entry(key.into()).or_default() += 1;
}

/// Censuses one SWF file. Never stops at the first error: every problem
/// is recorded in `errors` or `unconsumed`.
pub fn collect(id: &str, player: &str, bytes: &[u8]) -> GameCensus {
    let mut c = GameCensus {
        id: id.to_string(),
        player: player.to_string(),
        bytes: bytes.len(),
        ..Default::default()
    };
    let mut d = StreamDecoder::new();
    if let Err(e) = d.push(bytes) {
        c.errors.push(format!("decode: {e}"));
    }
    if let Err(e) = d.finish() {
        c.errors.push(format!("decode: {e}"));
    }
    let Some(h) = d.header().cloned() else {
        c.errors.push("no SWF header".into());
        return c;
    };
    c.swf_version = h.version;
    c.compression = match h.compression {
        Compression::None => "fws",
        Compression::Zlib => "cws",
        Compression::Lzma => "zws",
    }
    .into();
    c.stage = [
        (h.stage.x_max - h.stage.x_min) as f32 / 20.0,
        (h.stage.y_max - h.stage.y_min) as f32 / 20.0,
    ];
    c.frame_rate = h.frame_rate;
    let mut records = Vec::new();
    while let Some(t) = d.next_tag() {
        records.push(t);
    }
    let mut w = Walker {
        c,
        version: h.version,
        fonts: HashMap::new(),
        edit_fonts: Vec::new(),
        is_as3: false,
        ctx: String::new(),
    };
    w.walk(&records, 0);
    w.finish()
}

struct Walker {
    c: GameCensus,
    version: u8,
    /// Font id -> (name, has glyphs).
    fonts: HashMap<u16, (String, bool)>,
    /// Font ids used by DefineEditText without UseOutlines (device text).
    edit_fonts: Vec<u16>,
    is_as3: bool,
    /// The tag being walked, for messages.
    ctx: String,
}

/// Approximate start of a DefineSprite's inner tag stream in the file.
fn sprite_body_offset(rec: &TagRecord) -> usize {
    let hdr = if rec.data.len() >= 63 { 6 } else { 2 };
    rec.offset + hdr + 4
}

fn sizes_name(rate: u8) -> &'static str {
    match rate {
        0 => "5.5 kHz",
        1 => "11 kHz",
        2 => "22 kHz",
        _ => "44 kHz",
    }
}

fn sound_format_name(format: u8) -> String {
    match format {
        0 => "uncompressed native".into(),
        1 => "ADPCM".into(),
        2 => "MP3".into(),
        3 => "uncompressed LE".into(),
        4 => "Nellymoser 16 kHz".into(),
        5 => "Nellymoser 8 kHz".into(),
        6 => "Nellymoser".into(),
        11 => "Speex".into(),
        f => format!("format {f}"),
    }
}

fn video_codec_name(codec: u8) -> String {
    match codec {
        2 => "Sorenson H.263".into(),
        3 => "Screen video".into(),
        4 => "VP6".into(),
        5 => "VP6 alpha".into(),
        6 => "Screen video v2".into(),
        c => format!("codec {c}"),
    }
}

fn filter_name(f: &Filter) -> &'static str {
    match f {
        Filter::DropShadow { .. } => "DropShadow",
        Filter::Blur { .. } => "Blur",
        Filter::Glow { .. } => "Glow",
        Filter::Bevel { .. } => "Bevel",
        Filter::GradientGlow { .. } => "GradientGlow",
        Filter::Convolution { .. } => "Convolution",
        Filter::ColorMatrix { .. } => "ColorMatrix",
        Filter::GradientBevel { .. } => "GradientBevel",
    }
}

fn image_kind(data: &[u8]) -> &'static str {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        "PNG"
    } else if data.starts_with(b"GIF8") {
        "GIF"
    } else {
        "JPEG"
    }
}

fn is_swf(data: &[u8]) -> bool {
    data.len() > 8 && matches!(&data[..3], b"FWS" | b"CWS" | b"ZWS")
}

fn ends_swf(s: &str) -> bool {
    s.to_ascii_lowercase().ends_with(".swf")
}

impl Walker {
    fn walk(&mut self, records: &[TagRecord], depth: usize) {
        for rec in records {
            self.tag(rec, depth);
        }
    }

    fn tag(&mut self, rec: &TagRecord, depth: usize) {
        let name = tag_name(rec.code);
        let key = if name == "Unknown" {
            format!("Unknown({})", rec.code)
        } else {
            name.to_string()
        };
        inc(&mut self.c.tags, key.clone());
        self.ctx = format!("{key} at {}", rec.offset);
        if rec.truncated {
            self.c
                .errors
                .push(format!("{key} at {}: tag cut off by end of file", rec.offset));
        }
        let (tag, left) = match parse_tag(rec, self.version) {
            Ok(x) => x,
            Err(e) => {
                self.c.errors.push(format!("{key} at {}: {e}", rec.offset));
                return;
            }
        };
        if left > 0 {
            self.c.unconsumed.push(Unconsumed {
                tag: key.clone(),
                offset: rec.offset,
                left: left as isize,
            });
        }
        let v = self.version;
        match tag {
            Tag::DefineSprite { tags, .. } => {
                let base = sprite_body_offset(rec);
                let mut inner = Vec::new();
                for r in tag_records(tags, base) {
                    match r {
                        Ok(r) => inner.push(r),
                        Err(e) => self.c.errors.push(format!(
                            "DefineSprite at {}: inner tag header: {e}",
                            rec.offset
                        )),
                    }
                }
                self.walk(&inner, depth + 1);
            }
            Tag::FileAttributes { is_as3, .. } => self.is_as3 |= is_as3,
            Tag::DoAction(a) => self.actions(a, &[], 0),
            Tag::DoInitAction { actions, .. } => self.actions(actions, &[], 0),
            Tag::PlaceObject(p) => {
                for ca in p.clip_actions.iter().flatten() {
                    self.actions(ca.actions, &[], 0);
                }
                for f in p.filters.iter().flatten() {
                    inc(&mut self.c.filters, filter_name(f));
                }
                if let Some(b) = p.blend_mode {
                    inc(&mut self.c.blend_modes, format!("{b:?}"));
                }
            }
            Tag::DefineButton(b) => {
                for ba in &b.actions {
                    self.actions(ba.actions, &[], 0);
                }
                for r in &b.records {
                    for f in r.filters.iter().flatten() {
                        inc(&mut self.c.filters, filter_name(f));
                    }
                    if let Some(bm) = r.blend_mode {
                        inc(&mut self.c.blend_modes, format!("{bm:?}"));
                    }
                }
            }
            Tag::DoAbc { data, .. } => {
                self.is_as3 = true;
                match parse_abc(data) {
                    Ok(abc) => self.abc(&abc, rec.offset),
                    Err(e) => self.c.errors.push(format!("{key} at {}: abc: {e}", rec.offset)),
                }
            }
            Tag::DefineShape(s) => {
                self.styles(&s.styles, "");
                for r in &s.records {
                    if let ShapeRecord::StyleChange {
                        new_styles: Some(ns),
                        ..
                    } = r
                    {
                        self.styles(ns, "");
                    }
                }
            }
            Tag::DefineMorphShape(m) => {
                for (f, _) in &m.fills {
                    self.fill(f, "morph ");
                }
                for (l, _) in &m.lines {
                    self.line(l, "morph ");
                }
            }
            Tag::DefineBits { .. } => inc(&mut self.c.bitmap_kinds, "DefineBits (JPEG + JPEGTables)"),
            Tag::DefineBitsJpeg2 { data, .. } => inc(
                &mut self.c.bitmap_kinds,
                format!("DefineBitsJPEG2 {}", image_kind(data)),
            ),
            Tag::DefineBitsJpeg3 { data, deblock, .. } => inc(
                &mut self.c.bitmap_kinds,
                format!(
                    "{} {} + alpha",
                    if deblock.is_some() { "DefineBitsJPEG4" } else { "DefineBitsJPEG3" },
                    image_kind(data)
                ),
            ),
            Tag::DefineBitsLossless {
                version, format, ..
            } => {
                let f = match format {
                    3 => "8-bit palette",
                    4 => "15-bit RGB",
                    5 => "32-bit",
                    _ => "unknown format",
                };
                let t = if version == 2 { "DefineBitsLossless2" } else { "DefineBitsLossless" };
                inc(&mut self.c.bitmap_kinds, format!("{t} {f}"));
            }
            Tag::DefineSound { format, rate, .. } => inc(
                &mut self.c.sound_formats,
                format!("{} {}", sound_format_name(format), sizes_name(rate)),
            ),
            Tag::SoundStreamHead {
                format,
                rate,
                samples_per_block,
                ..
            } if samples_per_block > 0 => {
                // Flash writes an empty head (0 samples per block) into
                // every sprite; only heads with samples describe a stream.
                inc(
                    &mut self.c.stream_formats,
                    format!("{} {}", sound_format_name(format), sizes_name(rate)),
                )
            }
            Tag::DefineVideoStream { codec, .. } => {
                inc(&mut self.c.video_codecs, video_codec_name(codec))
            }
            Tag::DefineFont(f) => {
                let name = f.name.map(|n| n.decode(v).into_owned());
                let has_glyphs = !f.glyphs.is_empty() || f.cff.is_some_and(|d| !d.is_empty());
                let entry = self.fonts.entry(f.id).or_insert((String::new(), has_glyphs));
                entry.1 = has_glyphs;
                if let Some(n) = name {
                    entry.0 = n;
                }
            }
            Tag::DefineFontInfo { id, name, .. } => {
                let n = name.decode(v).into_owned();
                self.fonts.entry(id).or_insert((String::new(), true)).0 = n;
            }
            Tag::DefineEditText(t) => {
                // A font class names an embedded font; only a font id
                // without UseOutlines is rendered with a device font.
                if let Some(id) = t.font_id.filter(|_| t.font_class.is_none()) {
                    if t.flags & EDIT_USE_OUTLINES == 0 {
                        self.edit_fonts.push(id);
                    }
                }
                if t.flags & EDIT_HTML != 0 {
                    if let Some(text) = t.initial_text {
                        for face in html_faces(&text.decode(v)) {
                            self.c.device_fonts.insert(face);
                        }
                    }
                }
            }
            Tag::DefineBinaryData { id, data } if is_swf(data) && depth < 8 => {
                let nested = collect(
                    &format!("{}#binary{id}", self.c.id),
                    &self.c.player,
                    data,
                );
                self.c.nested.push(nested);
            }
            _ => {}
        }
    }

    fn styles(&mut self, s: &ShapeStyles, prefix: &str) {
        for f in &s.fills {
            self.fill(f, prefix);
        }
        for l in &s.lines {
            self.line(l, prefix);
        }
    }

    fn line(&mut self, l: &LineStyle, prefix: &str) {
        if let Some(f) = &l.fill {
            let p = format!("{prefix}line ");
            self.fill(f, &p);
        }
    }

    fn fill(&mut self, f: &FillStyle, prefix: &str) {
        let spread = |g: &flint_swf::Gradient| match g.spread {
            0 => "pad",
            1 => "reflect",
            2 => "repeat",
            _ => "reserved",
        };
        let key = match f {
            FillStyle::Solid(_) => "solid".to_string(),
            FillStyle::Linear(_, g) => format!("linear gradient ({})", spread(g)),
            FillStyle::Radial(_, g) => format!("radial gradient ({})", spread(g)),
            FillStyle::Focal(_, g) => format!("focal gradient ({})", spread(g)),
            FillStyle::Bitmap {
                smoothed,
                repeating,
                ..
            } => format!(
                "bitmap ({}, {})",
                if *repeating { "repeating" } else { "clipped" },
                if *smoothed { "smoothed" } else { "hard edges" }
            ),
        };
        inc(&mut self.c.fills, format!("{prefix}{key}"));
    }

    /// Decodes an action block by following control flow from its start,
    /// so junk bytes that obfuscators hide behind jumps are not read.
    /// `pool` is the ConstantPool in force where the block was defined.
    fn actions(&mut self, data: &[u8], pool: &[String], depth: usize) {
        if depth > 64 {
            self.c.errors.push("actions: function nesting over 64".into());
            return;
        }
        let v = self.version;
        let mut pool: Vec<String> = pool.to_vec();
        let mut todo: BTreeSet<usize> = BTreeSet::from([0]);
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        while let Some(start) = todo.pop_first() {
            let mut pos = start;
            let mut last_push: Option<String> = None;
            let mut stack = ConstStack::default();
            loop {
                if pos >= data.len() || !seen.insert(pos) {
                    break;
                }
                let Some(item) = decode_actions(&data[pos..], v).next() else {
                    break; // ActionEnd
                };
                let action = match item {
                    Ok((_, a)) => a,
                    Err(e) => {
                        self.c
                            .errors
                            .push(format!("{}: action at {pos}: {e}", self.ctx));
                        break;
                    }
                };
                let code = data[pos];
                let mut next = pos + 1;
                if code >= 0x80 {
                    let len = data
                        .get(pos + 1..pos + 3)
                        .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
                        .unwrap_or(0);
                    next = pos + 3 + len;
                }
                inc(&mut self.c.avm1_actions, action_name(&action));
                let mut push = None;
                match &action {
                    Action::ConstantPool(p) => {
                        pool = p.iter().map(|s| s.decode(v).into_owned()).collect();
                        for s in &pool {
                            if ends_swf(s) {
                                self.c.external_swfs.insert(s.clone());
                            }
                        }
                    }
                    Action::Push(values) => {
                        for val in values {
                            let s = match val {
                                PushValue::Str(s) => Some(s.decode(v).into_owned()),
                                PushValue::Constant(i) => pool.get(*i as usize).cloned(),
                                _ => None,
                            };
                            if let Some(s) = &s {
                                if ends_swf(s) {
                                    self.c.external_swfs.insert(s.clone());
                                }
                            }
                            push = Some(s);
                        }
                    }
                    Action::GetVariable
                    | Action::GetMember
                    | Action::CallFunction
                    | Action::CallMethod
                    | Action::NewObject
                    | Action::NewMethod => {
                        if let Some(name) = last_push.take() {
                            if !name.is_empty() && name.len() <= 64 {
                                inc(&mut self.c.avm1_names, name);
                            }
                        }
                    }
                    Action::GetUrl { url, .. } => {
                        let s = url.decode(v);
                        if ends_swf(&s) {
                            self.c.external_swfs.insert(s.into_owned());
                        }
                    }
                    Action::DefineFunction { body, .. } | Action::DefineFunction2 { body, .. } => {
                        next += body.len();
                        self.actions(body, &pool, depth + 1);
                    }
                    Action::With { body } => {
                        next += body.len();
                        self.actions(body, &pool, depth + 1);
                    }
                    Action::Try {
                        try_body,
                        catch_body,
                        finally_body,
                        ..
                    } => {
                        // Skipped sizes are counted even when a block is absent.
                        let sizes = data
                            .get(pos + 4..pos + 10)
                            .map(|b| {
                                u16::from_le_bytes([b[0], b[1]]) as usize
                                    + u16::from_le_bytes([b[2], b[3]]) as usize
                                    + u16::from_le_bytes([b[4], b[5]]) as usize
                            })
                            .unwrap_or(0);
                        next += sizes;
                        self.actions(try_body, &pool, depth + 1);
                        for b in [catch_body, finally_body].into_iter().flatten() {
                            self.actions(b, &pool, depth + 1);
                        }
                    }
                    _ => {}
                }
                last_push = push.flatten();
                // Obfuscators guard junk with constant conditions; follow
                // only the branch a constant condition takes.
                let cond = stack.step(&action);
                match action {
                    Action::Jump(off) => {
                        let t = next as isize + off as isize;
                        if t >= 0 {
                            todo.insert(t as usize);
                        }
                        break;
                    }
                    Action::If(off) => {
                        let t = next as isize + off as isize;
                        match cond {
                            Some(true) => {
                                if t >= 0 {
                                    todo.insert(t as usize);
                                }
                                break;
                            }
                            Some(false) => {}
                            None => {
                                if t >= 0 {
                                    todo.insert(t as usize);
                                }
                            }
                        }
                    }
                    Action::Return | Action::Throw => break,
                    _ => {}
                }
                pos = next;
            }
        }
    }

    fn abc(&mut self, abc: &AbcFile, offset: usize) {
        let p = &abc.pool;
        let s = |i: u32| -> String {
            p.strings
                .get(i as usize)
                .map(|s| s.decode(10).into_owned())
                .unwrap_or_default()
        };
        for st in &p.strings {
            let st = st.decode(10);
            if ends_swf(&st) {
                self.c.external_swfs.insert(st.into_owned());
            }
        }
        for m in &p.multinames {
            if let Multiname::QName { ns, name, .. } = m {
                let Some(ns) = p.namespaces.get(*ns as usize) else {
                    continue;
                };
                if ns.kind != NS_PACKAGE {
                    continue;
                }
                let pkg = s(ns.name);
                let n = s(*name);
                // The public package also names every public member, so
                // only capitalised names (classes by AS3 convention) and
                // the top-level int, uint and void types count.
                let class_like = n.starts_with(|c: char| c.is_ascii_uppercase())
                    || matches!(n.as_str(), "int" | "uint" | "void");
                if pkg.is_empty() {
                    if class_like {
                        inc(&mut self.c.avm2_classes, n);
                    }
                } else if pkg == "flash" || pkg.starts_with("flash.") {
                    inc(&mut self.c.avm2_classes, format!("{pkg}::{n}"));
                }
            }
        }
        let mname = |i: u32| -> Option<String> {
            match p.multinames.get(i as usize)? {
                Multiname::QName { name, .. }
                | Multiname::RtQName { name, .. }
                | Multiname::Multiname { name, .. } => Some(s(*name)),
                Multiname::TypeName { base, .. } => match p.multinames.get(*base as usize)? {
                    Multiname::QName { name, .. } | Multiname::Multiname { name, .. } => {
                        Some(s(*name))
                    }
                    _ => None,
                },
                _ => None,
            }
        };
        for (bi, body) in abc.bodies.iter().enumerate() {
            for op in decode_ops(body.code) {
                let op = match op {
                    Ok((_, op)) => op,
                    Err(e) => {
                        self.c
                            .errors
                            .push(format!("DoABC at {offset}: body {bi}: {e}"));
                        break;
                    }
                };
                inc(&mut self.c.avm2_ops, op_name(&op));
                let member = match op {
                    Op::GetProperty(i)
                    | Op::SetProperty(i)
                    | Op::InitProperty(i)
                    | Op::GetLex(i)
                    | Op::FindPropStrict(i)
                    | Op::CallProperty(i, _)
                    | Op::CallPropVoid(i, _)
                    | Op::CallPropLex(i, _)
                    | Op::CallSuper(i, _)
                    | Op::ConstructProp(i, _) => Some(i),
                    _ => None,
                };
                if let Some(n) = member.and_then(mname) {
                    if !n.is_empty() {
                        inc(&mut self.c.avm2_members, n);
                    }
                }
            }
        }
    }

    fn finish(mut self) -> GameCensus {
        for id in &self.edit_fonts {
            if let Some((name, _)) = self.fonts.get(id) {
                if !name.is_empty() {
                    self.c.device_fonts.insert(name.clone());
                }
            }
        }
        for (name, has_glyphs) in self.fonts.values() {
            if !has_glyphs && !name.is_empty() {
                self.c.device_fonts.insert(name.clone());
            }
        }
        self.c.avm = if self.is_as3 { "avm2" } else { "avm1" }.into();
        self.c
    }
}

/// Constant values on the AVM1 stack, enough to fold the opaque
/// predicates obfuscators write (`push a, b; equals; not; if`). Anything
/// it does not model makes the stack unknown.
#[derive(Default)]
struct ConstStack {
    v: Vec<Option<f64>>,
}

impl ConstStack {
    fn pop(&mut self) -> Option<f64> {
        self.v.pop().flatten()
    }

    fn bin(&mut self, f: impl Fn(f64, f64) -> f64) {
        let b = self.pop();
        let a = self.pop();
        self.v.push(match (a, b) {
            (Some(a), Some(b)) => Some(f(a, b)),
            _ => None,
        });
    }

    /// Applies `a`. For `If`, returns the popped condition when known.
    fn step(&mut self, a: &Action) -> Option<bool> {
        let b = |x: bool| if x { 1.0 } else { 0.0 };
        let int = |x: f64| x as i64 as i32;
        match a {
            Action::Push(values) => {
                for val in values {
                    self.v.push(match val {
                        PushValue::Bool(x) => Some(b(*x)),
                        PushValue::I32(x) => Some(*x as f64),
                        PushValue::F32(x) => Some(*x as f64),
                        PushValue::F64(x) => Some(*x),
                        _ => None,
                    });
                }
            }
            Action::Equals | Action::Equals2 | Action::StrictEquals => {
                self.bin(|x, y| b(x == y))
            }
            Action::Less | Action::Less2 => self.bin(|x, y| b(x < y)),
            Action::Greater => self.bin(|x, y| b(x > y)),
            Action::Add | Action::Add2 => self.bin(|x, y| x + y),
            Action::Subtract => self.bin(|x, y| x - y),
            Action::Multiply => self.bin(|x, y| x * y),
            Action::BitXor => self.bin(|x, y| (int(x) ^ int(y)) as f64),
            Action::BitAnd => self.bin(|x, y| (int(x) & int(y)) as f64),
            Action::BitOr => self.bin(|x, y| (int(x) | int(y)) as f64),
            Action::Not => {
                let x = self.pop();
                self.v.push(x.map(|x| b(x == 0.0 || x.is_nan())));
            }
            Action::PushDuplicate => {
                let x = self.v.last().copied().flatten();
                self.v.push(x);
            }
            Action::Pop => {
                self.pop();
            }
            Action::If(_) => {
                let c = self.pop();
                return c.map(|x| x != 0.0 && !x.is_nan());
            }
            _ => self.v.clear(),
        }
        None
    }
}

/// `face="…"` values in HTML text (device fonts named by markup).
fn html_faces(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("face=") {
        let start = from + i + 5;
        let rest = &html[start..];
        let q = rest.chars().next();
        if let Some(q @ ('"' | '\'')) = q {
            if let Some(end) = rest[1..].find(q) {
                let face = rest[1..1 + end].trim();
                if !face.is_empty() {
                    out.push(face.to_string());
                }
                from = start + 1 + end;
                continue;
            }
        }
        from = start;
    }
    out
}

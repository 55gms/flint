//! Dynamic and input text fields: formats, the HTML subset, layout,
//! editing, and the device fonts (Noto subsets) that stand in for system
//! fonts.
//!
//! Units: bounds and layout are twips; `Format` sizes and margins are
//! pixels, as scripts see them. Text is kept as chars, each with an index
//! into a small format palette; line breaks are '\r', as Flash keeps them.

use std::cell::Cell;
use std::rc::Rc;

use flint_swf::tags::text::{
    EDIT_AUTO_SIZE, EDIT_BORDER, EDIT_HTML, EDIT_MULTILINE, EDIT_NO_SELECT, EDIT_PASSWORD, EDIT_READ_ONLY, EDIT_USE_OUTLINES,
    EDIT_WORD_WRAP,
};

use crate::geom::Bounds;
use crate::library::{CharacterId, EditTextDef, FontDef, Library, ShapeDef};

/// The 2 px gutter Flash keeps inside a field's bounds.
pub const GUTTER: f32 = 40.0;

/// Device font faces, by index into `Player::device_fonts`.
pub const DEVICE_FILES: [&str; 5] =
    ["NotoSans-Regular", "NotoSans-Bold", "NotoSerif-Regular", "NotoSerif-Bold", "NotoSansMono-Regular"];
/// Character ids the device fonts' glyphs are cached under (above any id
/// a SWF uses in practice).
pub const DEVICE_FONT_BASE: CharacterId = 0xFFE0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
    Justify,
}

impl Align {
    pub fn name(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Right => "right",
            Align::Center => "center",
            Align::Justify => "justify",
        }
    }

    pub fn parse(s: &str) -> Option<Align> {
        match s.to_ascii_lowercase().as_str() {
            "left" => Some(Align::Left),
            "right" => Some(Align::Right),
            "center" => Some(Align::Center),
            "justify" => Some(Align::Justify),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Format {
    pub font: Rc<str>,
    /// Pixels.
    pub size: f32,
    /// 0xRRGGBB.
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub url: Rc<str>,
    pub target: Rc<str>,
    pub align: Align,
    pub left_margin: f32,
    pub right_margin: f32,
    pub indent: f32,
    pub leading: f32,
    pub block_indent: f32,
    pub bullet: bool,
    pub letter_spacing: f32,
    pub kerning: bool,
    pub tab_stops: Rc<[f32]>,
}

impl Default for Format {
    /// A new field's format (createTextField): Times New Roman 12, black.
    fn default() -> Self {
        Format {
            font: Rc::from("Times New Roman"),
            size: 12.0,
            color: 0,
            bold: false,
            italic: false,
            underline: false,
            url: Rc::from(""),
            target: Rc::from(""),
            align: Align::Left,
            left_margin: 0.0,
            right_margin: 0.0,
            indent: 0.0,
            leading: 0.0,
            block_indent: 0.0,
            bullet: false,
            letter_spacing: 0.0,
            kerning: false,
            tab_stops: Rc::from(Vec::new()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoSize {
    None,
    Left,
    Center,
    Right,
}

impl AutoSize {
    pub fn name(self) -> &'static str {
        match self {
            AutoSize::None => "none",
            AutoSize::Left => "left",
            AutoSize::Center => "center",
            AutoSize::Right => "right",
        }
    }

    pub fn parse(s: &str) -> AutoSize {
        match s {
            "left" => AutoSize::Left,
            "center" => AutoSize::Center,
            "right" => AutoSize::Right,
            _ => AutoSize::None,
        }
    }
}

/// One glyph to draw: `font.glyphs[index]` scaled by `scale` with its
/// origin at (x, y), the baseline, in the field's twips.
#[derive(Debug, Clone)]
pub struct PlacedGlyph {
    pub font: Rc<FontDef>,
    pub index: u16,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub color: u32,
    pub ch: usize,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Line {
    pub start: usize,
    pub end: usize,
    /// Top of the line from the text's top (no gutter, no scroll).
    pub top: f32,
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    pub width: f32,
}

impl Line {
    pub fn height(&self) -> f32 {
        self.ascent + self.descent
    }
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub glyphs: Vec<PlacedGlyph>,
    pub lines: Vec<Line>,
    /// Underlines: (x, baseline y, width, colour), text coordinates.
    pub rules: Vec<(f32, f32, f32, u32)>,
    /// Left edge of every char and one past the end, text coordinates.
    pub char_x: Vec<f32>,
    /// The line each char (and the end) is on.
    pub char_line: Vec<u32>,
    pub text_width: f32,
    pub text_height: f32,
}

/// Embedded and device fonts for layout. Device fonts not loaded yet are
/// recorded in `missing` (a bit per face).
pub struct Fonts<'a> {
    pub lib: &'a Library,
    pub device: &'a [Option<Rc<FontDef>>],
    pub missing: Cell<u8>,
}

/// The device face a font name maps to.
pub fn device_face(name: &str, bold: bool) -> usize {
    let n = name.to_ascii_lowercase();
    let mono = n == "_typewriter" || n.contains("courier") || n.contains("mono") || n.contains("consol") || n.contains("lucida console");
    let serif = !mono
        && (n == "_serif" || n.contains("times") || n.contains("georgia") || n.contains("garamond") || (n.contains("serif") && !n.contains("sans")));
    match (mono, serif, bold) {
        (true, _, _) => 4,
        (_, true, false) => 2,
        (_, true, true) => 3,
        (_, false, false) => 0,
        (_, false, true) => 1,
    }
}

impl Fonts<'_> {
    fn device(&self, name: &str, bold: bool) -> Option<Rc<FontDef>> {
        let face = device_face(name, bold);
        match self.device.get(face).cloned().flatten() {
            Some(f) => Some(f),
            None => {
                self.missing.set(self.missing.get() | 1 << face);
                // A bold face still loading: draw the regular one meanwhile.
                if bold {
                    let regular = device_face(name, false);
                    return self.device.get(regular).cloned().flatten();
                }
                None
            }
        }
    }

    /// The font a format draws with: an embedded font of that name when
    /// `embed`, else a device font.
    fn resolve(&self, f: &Format, embed: bool, fallback: Option<CharacterId>) -> Option<Rc<FontDef>> {
        if embed {
            let want = (f.bold as u8) | (f.italic as u8) << 1;
            let mut any = None;
            for font in self.lib.fonts_named(&f.font) {
                let style = font.flags & 0x03;
                if style == want {
                    return Some(font.clone());
                }
                any.get_or_insert_with(|| font.clone());
            }
            return any.or_else(|| fallback.and_then(|id| self.lib.font(id).cloned()).filter(|f| !f.glyphs.is_empty()));
        }
        self.device(&f.font, f.bold)
    }
}

/// The glyph index of `c` in `font`.
pub fn glyph_index(font: &FontDef, c: char) -> Option<usize> {
    let code = u32::from(c);
    if code > 0xFFFF {
        return None;
    }
    let code = code as u16;
    match font.codes.binary_search(&code) {
        Ok(i) => Some(i),
        Err(_) => font.codes.iter().position(|&x| x == code),
    }
}

#[derive(Debug, Clone)]
pub struct TextField {
    /// Twips, in the node's own coordinates.
    pub bounds: Bounds,
    chars: Vec<char>,
    fmts: Vec<u16>,
    formats: Vec<Format>,
    pub new_format: Format,
    pub html: bool,
    pub multiline: bool,
    pub word_wrap: bool,
    pub password: bool,
    pub selectable: bool,
    pub border: bool,
    pub border_color: u32,
    pub background: bool,
    pub background_color: u32,
    pub input: bool,
    pub embed_fonts: bool,
    pub condense_white: bool,
    pub max_chars: u32,
    pub restrict: Option<String>,
    pub variable: Option<String>,
    pub auto_size: AutoSize,
    /// First visible line, 1-based.
    pub scroll: u32,
    /// Pixels.
    pub hscroll: f32,
    /// (anchor, caret) char indices.
    pub sel: (usize, usize),
    /// The SWF's font for a field placed from the timeline.
    pub def_font: Option<CharacterId>,
    /// The text last read from the bound variable.
    pub var_text: Option<String>,
    version: u32,
    layout: Option<Rc<Layout>>,
    layout_key: (u32, u32),
}

impl TextField {
    /// A field made by createTextField: (x, y, w, h) in pixels.
    pub fn new(w: f32, h: f32) -> TextField {
        TextField {
            bounds: Bounds::new(0.0, 0.0, w * 20.0, h * 20.0),
            chars: Vec::new(),
            fmts: Vec::new(),
            formats: Vec::new(),
            new_format: Format::default(),
            html: false,
            multiline: false,
            word_wrap: false,
            password: false,
            selectable: true,
            border: false,
            border_color: 0,
            background: false,
            background_color: 0xFFFFFF,
            input: false,
            embed_fonts: false,
            condense_white: false,
            max_chars: 0,
            restrict: None,
            variable: None,
            auto_size: AutoSize::None,
            scroll: 1,
            hscroll: 0.0,
            sel: (0, 0),
            def_font: None,
            var_text: None,
            version: 1,
            layout: None,
            layout_key: (0, 0),
        }
    }

    /// A field from DefineEditText.
    pub fn from_def(def: &EditTextDef, lib: &Library) -> TextField {
        let mut t = TextField::new(0.0, 0.0);
        t.bounds = def.bounds;
        let flags = def.flags;
        let mut f = Format::default();
        if let Some(id) = def.font_id {
            if let Some(font) = lib.font(id) {
                f.font = Rc::from(font.name.trim_end_matches('\0'));
                f.bold = font.flags & 0x01 != 0;
                f.italic = font.flags & 0x02 != 0;
            }
            t.def_font = Some(id);
        }
        if let Some(h) = def.height {
            f.size = h as f32 / 20.0;
        }
        if let Some(c) = def.color {
            f.color = (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32;
        }
        if let Some(l) = &def.layout {
            f.align = match l.align {
                1 => Align::Right,
                2 => Align::Center,
                3 => Align::Justify,
                _ => Align::Left,
            };
            f.left_margin = l.left_margin as f32 / 20.0;
            f.right_margin = l.right_margin as f32 / 20.0;
            f.indent = l.indent as f32 / 20.0;
            f.leading = l.leading as f32 / 20.0;
        }
        t.new_format = f;
        t.html = flags & EDIT_HTML != 0;
        t.multiline = flags & EDIT_MULTILINE != 0;
        t.word_wrap = flags & EDIT_WORD_WRAP != 0;
        t.password = flags & EDIT_PASSWORD != 0;
        t.input = flags & EDIT_READ_ONLY == 0;
        t.selectable = flags & EDIT_NO_SELECT == 0;
        t.border = flags & EDIT_BORDER != 0;
        t.background = t.border;
        t.embed_fonts = flags & EDIT_USE_OUTLINES != 0;
        t.max_chars = def.max_length.unwrap_or(0) as u32;
        t.auto_size = if flags & EDIT_AUTO_SIZE != 0 { AutoSize::Left } else { AutoSize::None };
        if !def.variable_name.is_empty() {
            t.variable = Some(def.variable_name.clone());
        }
        if let Some(s) = &def.initial_text {
            if t.html {
                t.set_html(s);
            } else {
                t.set_text(s);
            }
        }
        t
    }

    fn touch(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    fn intern(&mut self, f: &Format) -> u16 {
        if let Some(i) = self.formats.iter().position(|x| x == f) {
            return i as u16;
        }
        // Drop palette entries no char uses before growing.
        if self.formats.len() >= 256 {
            self.compact();
        }
        self.formats.push(f.clone());
        (self.formats.len() - 1) as u16
    }

    fn compact(&mut self) {
        let mut used = vec![false; self.formats.len()];
        for &i in &self.fmts {
            used[i as usize] = true;
        }
        let mut map = vec![0u16; self.formats.len()];
        let mut out = Vec::new();
        for (i, f) in self.formats.drain(..).enumerate() {
            if used[i] {
                map[i] = out.len() as u16;
                out.push(f);
            }
        }
        for i in &mut self.fmts {
            *i = map[*i as usize];
        }
        self.formats = out;
    }

    pub fn format_at(&self, i: usize) -> &Format {
        match self.fmts.get(i) {
            Some(&f) => &self.formats[f as usize],
            None => &self.new_format,
        }
    }

    /// The formats of chars `b..e` (the new format when empty).
    pub fn formats_in(&self, b: usize, e: usize) -> Vec<&Format> {
        let (b, e) = (b.min(self.chars.len()), e.min(self.chars.len()));
        if b >= e {
            return vec![self.format_at(b.min(self.chars.len().saturating_sub(1)))];
        }
        let mut seen: Vec<u16> = Vec::new();
        for &f in &self.fmts[b..e] {
            if !seen.contains(&f) {
                seen.push(f);
            }
        }
        seen.into_iter().map(|f| &self.formats[f as usize]).collect()
    }

    /// Changes the format of chars `b..e`.
    pub fn apply_format(&mut self, b: usize, e: usize, change: &dyn Fn(&mut Format)) {
        let (b, e) = (b.min(self.chars.len()), e.min(self.chars.len()));
        for i in b..e {
            let mut f = self.formats[self.fmts[i] as usize].clone();
            change(&mut f);
            let k = self.intern(&f);
            self.fmts[i] = k;
        }
        // Paragraph formats (align, margins …) apply to whole paragraphs.
        if b < e {
            let (pb, pe) = self.paragraph_span(b, e);
            for i in pb..pe {
                let mut f = self.formats[self.fmts[i] as usize].clone();
                let src = self.formats[self.fmts[b] as usize].clone();
                f.align = src.align;
                f.left_margin = src.left_margin;
                f.right_margin = src.right_margin;
                f.indent = src.indent;
                f.block_indent = src.block_indent;
                f.bullet = src.bullet;
                f.leading = src.leading;
                let k = self.intern(&f);
                self.fmts[i] = k;
            }
        }
        self.touch();
    }

    fn paragraph_span(&self, b: usize, e: usize) -> (usize, usize) {
        let mut pb = b;
        while pb > 0 && self.chars[pb - 1] != '\r' {
            pb -= 1;
        }
        let mut pe = e;
        while pe < self.chars.len() && self.chars[pe] != '\r' {
            pe += 1;
        }
        (pb, pe)
    }

    /// Replaces the text with plain text in the new format.
    pub fn set_text(&mut self, s: &str) {
        let s = normalize_newlines(s);
        let f = self.new_format.clone();
        self.chars = s.chars().collect();
        self.formats.clear();
        let k = self.intern(&f);
        self.fmts = vec![k; self.chars.len()];
        self.clamp_sel();
        self.touch();
    }

    /// Replaces the text with HTML.
    pub fn set_html(&mut self, s: &str) {
        let base = self.new_format.clone();
        let (chars, fmts) = parse_html(s, &base, self.condense_white);
        self.chars.clear();
        self.fmts.clear();
        self.formats.clear();
        for (c, f) in chars.into_iter().zip(fmts) {
            let k = self.intern(&f);
            self.chars.push(c);
            self.fmts.push(k);
        }
        self.clamp_sel();
        self.touch();
    }

    fn clamp_sel(&mut self) {
        let n = self.chars.len();
        self.sel = (self.sel.0.min(n), self.sel.1.min(n));
    }

    /// Replaces chars `b..e` with `s`, in the format of the char before
    /// `b` (or the new format).
    pub fn replace(&mut self, b: usize, e: usize, s: &str) {
        let n = self.chars.len();
        let (b, e) = (b.min(n), e.min(n).max(b.min(n)));
        let f = if b > 0 { self.format_at(b - 1).clone() } else if n > 0 { self.format_at(0).clone() } else { self.new_format.clone() };
        let k = self.intern(&f);
        let s = normalize_newlines(s);
        let new: Vec<char> = s.chars().collect();
        let len = new.len();
        self.chars.splice(b..e, new);
        self.fmts.splice(b..e, std::iter::repeat_n(k, len));
        self.sel = (b + len, b + len);
        self.touch();
    }

    /// The HTML Flash gives back for the field.
    pub fn html_text(&self) -> String {
        if !self.html {
            return self.text();
        }
        let mut out = String::new();
        let mut start = 0;
        loop {
            let end = self.chars[start..].iter().position(|&c| c == '\r').map(|p| start + p).unwrap_or(self.chars.len());
            let pf = self.format_at(start).clone();
            let tf = pf.left_margin != 0.0 || pf.right_margin != 0.0 || pf.indent != 0.0 || pf.leading != 0.0 || pf.block_indent != 0.0;
            if tf {
                out.push_str(&format!(
                    "<TEXTFORMAT LEFTMARGIN=\"{}\" RIGHTMARGIN=\"{}\" INDENT=\"{}\" BLOCKINDENT=\"{}\" LEADING=\"{}\">",
                    num(pf.left_margin),
                    num(pf.right_margin),
                    num(pf.indent),
                    num(pf.block_indent),
                    num(pf.leading)
                ));
            }
            if pf.bullet {
                out.push_str("<LI>");
            } else {
                out.push_str(&format!("<P ALIGN=\"{}\">", pf.align.name().to_ascii_uppercase()));
            }
            let mut i = start;
            if i == end {
                out.push_str(&font_open(&pf));
                out.push_str("</FONT>");
            }
            while i < end {
                let f = self.format_at(i).clone();
                let mut j = i;
                while j < end && *self.format_at(j) == f {
                    j += 1;
                }
                out.push_str(&font_open(&f));
                if !f.url.is_empty() {
                    out.push_str(&format!("<A HREF=\"{}\" TARGET=\"{}\">", escape(&f.url), escape(&f.target)));
                }
                if f.bold {
                    out.push_str("<B>");
                }
                if f.italic {
                    out.push_str("<I>");
                }
                if f.underline {
                    out.push_str("<U>");
                }
                let run: String = self.chars[i..j].iter().collect();
                out.push_str(&escape(&run));
                if f.underline {
                    out.push_str("</U>");
                }
                if f.italic {
                    out.push_str("</I>");
                }
                if f.bold {
                    out.push_str("</B>");
                }
                if !f.url.is_empty() {
                    out.push_str("</A>");
                }
                out.push_str("</FONT>");
                i = j;
            }
            out.push_str(if pf.bullet { "</LI>" } else { "</P>" });
            if tf {
                out.push_str("</TEXTFORMAT>");
            }
            if end >= self.chars.len() {
                break;
            }
            start = end + 1;
        }
        out
    }

    // ---- layout ----

    /// The layout, recomputed when the text or the loaded fonts changed.
    /// Auto-sized fields resize their bounds here.
    pub fn layout(&mut self, fonts: &Fonts, font_gen: u32) -> Rc<Layout> {
        let key = (self.version, font_gen);
        if let Some(l) = &self.layout {
            if self.layout_key == key {
                return l.clone();
            }
        }
        let l = Rc::new(self.compute_layout(fonts));
        // Fields whose device fonts are still loading lay out again later.
        self.layout_key = if fonts.missing.get() != 0 { (self.version, u32::MAX) } else { key };
        self.layout = Some(l.clone());
        if self.auto_size != AutoSize::None {
            let w = l.text_width + 2.0 * GUTTER;
            let h = l.text_height + 2.0 * GUTTER;
            let b = self.bounds;
            if !self.word_wrap {
                let (x0, x1) = match self.auto_size {
                    AutoSize::Left => (b.x0, b.x0 + w),
                    AutoSize::Right => (b.x1 - w, b.x1),
                    _ => {
                        let c = (b.x0 + b.x1) / 2.0;
                        (c - w / 2.0, c + w / 2.0)
                    }
                };
                self.bounds.x0 = x0;
                self.bounds.x1 = x1;
            }
            self.bounds.y1 = b.y0 + h;
        }
        self.clamp_scroll(&l);
        l
    }

    /// The cached layout, if any (no font access).
    pub fn cached_layout(&self) -> Option<Rc<Layout>> {
        self.layout.clone()
    }

    fn inner_width(&self) -> f32 {
        (self.bounds.x1 - self.bounds.x0 - 2.0 * GUTTER).max(0.0)
    }

    fn inner_height(&self) -> f32 {
        (self.bounds.y1 - self.bounds.y0 - 2.0 * GUTTER).max(0.0)
    }

    fn compute_layout(&self, fonts: &Fonts) -> Layout {
        let n = self.chars.len();
        let embed = self.embed_fonts;
        // Per-char metrics.
        struct M {
            adv: f32,
            asc: f32,
            desc: f32,
            glyph: Option<(Rc<FontDef>, u16, f32)>,
        }
        let mut cache: Vec<(u16, Option<Rc<FontDef>>)> = Vec::new();
        let mut ms: Vec<M> = Vec::with_capacity(n);
        for i in 0..n {
            let fi = self.fmts[i];
            let f = &self.formats[fi as usize];
            let font = match cache.iter().find(|(k, _)| *k == fi) {
                Some((_, font)) => font.clone(),
                None => {
                    let font = fonts.resolve(f, embed, self.def_font);
                    cache.push((fi, font.clone()));
                    font
                }
            };
            let size = f.size * 20.0;
            let c = if self.password && self.chars[i] != '\r' { '*' } else { self.chars[i] };
            let (asc, desc) = font_metrics(font.as_deref(), size);
            let mut m = M { adv: 0.0, asc, desc, glyph: None };
            if let Some(font) = &font {
                let scale = size / font.em;
                let gi = glyph_index(font, c).or_else(|| if c == '\u{a0}' { glyph_index(font, ' ') } else { None });
                match gi {
                    Some(gi) => {
                        let adv = match font.advances.get(gi) {
                            Some(&a) if !font.advances.is_empty() => a as f32 * scale,
                            _ => font.glyphs.get(gi).map(|g| g.bounds.x1.max(0.0) * scale).unwrap_or(0.0),
                        };
                        m.adv = adv;
                        m.glyph = Some((font.clone(), gi as u16, scale));
                    }
                    None if c == '\t' => m.adv = size * 2.0,
                    None => {}
                }
                if f.kerning && i + 1 < n && !font.kerning.is_empty() {
                    let (a, b) = (u32::from(c) as u16, u32::from(self.chars[i + 1]) as u16);
                    if let Some(k) = font.kerning.iter().find(|k| k.0 == a && k.1 == b) {
                        m.adv += k.2 as f32 * scale;
                    }
                }
            }
            if c != '\r' {
                m.adv += f.letter_spacing * 20.0;
            }
            ms.push(m);
        }

        let limit = self.inner_width();
        let mut layout = Layout { char_x: vec![0.0; n + 1], char_line: vec![0; n + 1], ..Layout::default() };
        let mut top = 0.0f32;
        let mut para_start = 0;
        let mut line_no = 0u32;
        loop {
            let para_end = self.chars[para_start..].iter().position(|&c| c == '\r').map(|p| para_start + p).unwrap_or(n);
            let pf = self.format_at(para_start).clone();
            // Break the paragraph into lines.
            let mut s = para_start;
            let mut first = true;
            loop {
                let left = (pf.left_margin + pf.block_indent + if first { pf.indent } else { 0.0 }) * 20.0
                    + if pf.bullet { pf.size * 20.0 * 1.5 } else { 0.0 };
                let right = pf.right_margin * 20.0;
                let avail = (limit - left - right).max(0.0);
                let mut x = 0.0;
                let mut e = s;
                let mut last_break: Option<usize> = None;
                while e < para_end {
                    let w = ms[e].adv;
                    if self.word_wrap && x + w > avail && e > s {
                        // Wrap at the last space, or mid-word when none.
                        if self.chars[e] == ' ' {
                            e += 1;
                            while e < para_end && self.chars[e] == ' ' {
                                e += 1;
                            }
                        } else if let Some(b) = last_break {
                            e = b;
                        }
                        break;
                    }
                    x += w;
                    if self.chars[e] == ' ' || self.chars[e] == '-' {
                        last_break = Some(e + 1);
                    }
                    e += 1;
                }
                // Line metrics.
                let (mut asc, mut desc, mut lead) = (0.0f32, 0.0f32, 0.0f32);
                for i in s..e {
                    asc = asc.max(ms[i].asc);
                    desc = desc.max(ms[i].desc);
                    lead = lead.max(self.format_at(i).leading * 20.0);
                }
                if s == e {
                    let i = s.min(n.saturating_sub(1));
                    if i < ms.len() {
                        asc = ms[i].asc;
                        desc = ms[i].desc;
                    } else {
                        let (a, d) = font_metrics(fonts.resolve(&pf, embed, self.def_font).as_deref(), pf.size * 20.0);
                        asc = a;
                        desc = d;
                    }
                    lead = pf.leading * 20.0;
                }
                // Width without trailing spaces, for alignment.
                let mut tw = 0.0;
                let mut vis_end = e;
                while vis_end > s && self.chars[vis_end - 1] == ' ' {
                    vis_end -= 1;
                }
                for m in &ms[s..vis_end] {
                    tw += m.adv;
                }
                let free = (avail - tw).max(0.0);
                let last_of_para = e >= para_end;
                let (mut lx, mut gap) = (left, 0.0);
                match pf.align {
                    Align::Left => {}
                    Align::Right => lx += free,
                    Align::Center => lx += free / 2.0,
                    Align::Justify => {
                        let spaces = self.chars[s..vis_end].iter().filter(|&&c| c == ' ').count();
                        if !last_of_para && spaces > 0 && self.word_wrap {
                            gap = free / spaces as f32;
                        }
                    }
                }
                let baseline = top + asc;
                let mut cx = lx;
                for i in s..e {
                    layout.char_x[i] = cx;
                    layout.char_line[i] = line_no;
                    let f = self.format_at(i);
                    if let Some((font, gi, scale)) = &ms[i].glyph {
                        if self.chars[i] != ' ' || self.password {
                            layout.glyphs.push(PlacedGlyph {
                                font: font.clone(),
                                index: *gi,
                                x: cx,
                                y: baseline,
                                scale: *scale,
                                color: f.color,
                                ch: i,
                            });
                        }
                    }
                    if f.underline && i < vis_end {
                        layout.rules.push((cx, baseline + 20.0, ms[i].adv, f.color));
                    }
                    cx += ms[i].adv;
                    if self.chars[i] == ' ' {
                        cx += gap;
                    }
                }
                if pf.bullet && first {
                    if let Some((font, gi, scale)) = fonts
                        .resolve(&pf, embed, self.def_font)
                        .and_then(|font| glyph_index(&font, '\u{2022}').map(|gi| (font.clone(), gi, pf.size * 20.0 / font.em)))
                    {
                        layout.glyphs.push(PlacedGlyph {
                            font,
                            index: gi as u16,
                            x: left - pf.size * 20.0,
                            y: baseline,
                            scale,
                            color: pf.color,
                            ch: s,
                        });
                    }
                }
                // The line break char sits at the end of its line.
                if e < n && e == para_end {
                    layout.char_x[e] = cx;
                    layout.char_line[e] = line_no;
                }
                layout.lines.push(Line { start: s, end: e, top, ascent: asc, descent: desc, leading: lead, width: tw + lx });
                layout.text_width = layout.text_width.max(tw + left + right);
                top += asc + desc + lead;
                line_no += 1;
                first = false;
                if e >= para_end {
                    break;
                }
                s = e;
            }
            if para_end >= n {
                if para_end == n {
                    layout.char_x[n] = layout.lines.last().map(|l| l.width).unwrap_or(0.0);
                    layout.char_line[n] = line_no.saturating_sub(1);
                    if n > 0 && self.chars[n - 1] == '\r' {
                        // A trailing break starts an empty last line.
                    }
                }
                break;
            }
            para_start = para_end + 1;
            if para_start == n {
                // Empty last paragraph after a trailing '\r'.
                let (a, d) = font_metrics(fonts.resolve(self.format_at(n - 1), embed, self.def_font).as_deref(), self.format_at(n - 1).size * 20.0);
                layout.lines.push(Line { start: n, end: n, top, ascent: a, descent: d, leading: 0.0, width: 0.0 });
                layout.char_x[n] = 0.0;
                layout.char_line[n] = line_no;
                break;
            }
        }
        if let Some(l) = layout.lines.last() {
            layout.text_height = l.top + l.height();
        }
        if n == 0 {
            layout.text_width = 0.0;
            layout.text_height = 0.0;
        }
        layout
    }

    fn clamp_scroll(&mut self, l: &Layout) {
        let max = self.max_scroll_of(l);
        self.scroll = self.scroll.clamp(1, max);
    }

    /// The highest first line that still fills the field.
    pub fn max_scroll_of(&self, l: &Layout) -> u32 {
        let h = self.inner_height();
        let n = l.lines.len();
        if n == 0 {
            return 1;
        }
        let bottom = l.lines[n - 1].top + l.lines[n - 1].height();
        let mut s = n;
        while s > 0 && bottom - l.lines[s - 1].top <= h + 0.5 {
            s -= 1;
        }
        (s + 1).min(n) as u32
    }

    /// The last line (1-based) fully shown at the current scroll.
    pub fn bottom_scroll_of(&self, l: &Layout) -> u32 {
        let h = self.inner_height();
        let first = (self.scroll as usize).saturating_sub(1).min(l.lines.len().saturating_sub(1));
        let Some(fl) = l.lines.get(first) else {
            return 1;
        };
        let mut last = first;
        for (i, line) in l.lines.iter().enumerate().skip(first) {
            if line.top + line.height() - fl.top <= h + 0.5 || i == first {
                last = i;
            } else {
                break;
            }
        }
        last as u32 + 1
    }

    /// The vertical offset the current scroll applies.
    pub fn scroll_offset(&self, l: &Layout) -> f32 {
        let i = (self.scroll as usize).saturating_sub(1);
        l.lines.get(i).map(|l| l.top).unwrap_or(0.0)
    }

    /// The char index nearest (x, y), field twips.
    pub fn hit_char(&self, l: &Layout, x: f32, y: f32) -> usize {
        let tx = x - self.bounds.x0 - GUTTER + self.hscroll * 20.0;
        let ty = y - self.bounds.y0 - GUTTER + self.scroll_offset(l);
        let Some(line) = l.lines.iter().find(|ln| ty < ln.top + ln.height() + ln.leading).or(l.lines.last()) else {
            return 0;
        };
        let mut best = line.start;
        for i in line.start..=line.end.min(self.chars.len()) {
            if i < line.end && self.chars.get(i) == Some(&'\r') {
                best = i;
                break;
            }
            let cx = l.char_x[i];
            let next = if i < line.end { l.char_x[i + 1] } else { cx };
            if i == line.end || tx < (cx + next) / 2.0 {
                best = i;
                break;
            }
            best = i + 1;
        }
        best.min(self.chars.len())
    }

    /// The caret's (x, top, height) at char index `i`, field twips.
    pub fn caret_rect(&self, l: &Layout, i: usize) -> (f32, f32, f32) {
        let i = i.min(self.chars.len());
        let line = l.char_line.get(i).copied().unwrap_or(0) as usize;
        let ln = l.lines.get(line).copied().unwrap_or_default();
        let x = l.char_x.get(i).copied().unwrap_or(0.0);
        let h = if ln.height() > 0.0 { ln.height() } else { self.new_format.size * 20.0 };
        (self.bounds.x0 + GUTTER + x - self.hscroll * 20.0, self.bounds.y0 + GUTTER + ln.top - self.scroll_offset(l), h)
    }

    /// Scrolls so the caret's line is visible.
    pub fn scroll_to_caret(&mut self, l: &Layout) {
        let line = l.char_line.get(self.sel.1).copied().unwrap_or(0) + 1;
        if line < self.scroll {
            self.scroll = line;
        }
        while self.scroll < line && self.bottom_scroll_of(l) < line {
            self.scroll += 1;
        }
    }

    // ---- editing ----

    pub fn selection(&self) -> (usize, usize) {
        (self.sel.0.min(self.sel.1), self.sel.0.max(self.sel.1))
    }

    fn allowed(&self, c: char) -> bool {
        if c == '\r' {
            return self.multiline;
        }
        match &self.restrict {
            None => true,
            Some(r) => restrict_allows(r, c),
        }
    }

    /// Types `s` over the selection, as an input field does. Returns
    /// whether the text changed.
    pub fn type_text(&mut self, s: &str) -> bool {
        let s = normalize_newlines(s);
        let (b, e) = self.selection();
        let room = if self.max_chars > 0 { (self.max_chars as usize).saturating_sub(self.chars.len() - (e - b)) } else { usize::MAX };
        let mut ins: String = s.chars().filter(|&c| self.allowed(c)).take(room).collect();
        if !self.multiline {
            ins.retain(|c| c != '\r');
        }
        if ins.is_empty() && b == e {
            return false;
        }
        self.replace(b, e, &ins);
        true
    }

    /// Backspace (`forward` false) or Delete.
    pub fn delete(&mut self, forward: bool) -> bool {
        let (b, e) = self.selection();
        if b != e {
            self.replace(b, e, "");
            return true;
        }
        if forward {
            if e >= self.chars.len() {
                return false;
            }
            self.replace(e, e + 1, "");
        } else {
            if b == 0 {
                return false;
            }
            self.replace(b - 1, b, "");
        }
        true
    }

    /// Moves the caret (extending the selection with `shift`).
    pub fn move_caret(&mut self, to: usize, shift: bool) {
        let to = to.min(self.chars.len());
        self.sel = if shift { (self.sel.0, to) } else { (to, to) };
        self.touch_sel();
    }

    fn touch_sel(&mut self) {
        // Selection changes need no relayout; nothing cached depends on it.
    }

    pub fn select_all(&mut self) {
        self.sel = (0, self.chars.len());
    }

    /// The start of the word left of `i` (ctrl+left).
    pub fn word_left(&self, i: usize) -> usize {
        let mut i = i.min(self.chars.len());
        while i > 0 && !self.chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        while i > 0 && self.chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        i
    }

    pub fn word_right(&self, i: usize) -> usize {
        let n = self.chars.len();
        let mut i = i.min(n);
        while i < n && self.chars[i].is_alphanumeric() {
            i += 1;
        }
        while i < n && !self.chars[i].is_alphanumeric() {
            i += 1;
        }
        i
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    /// Something visual changed that layout does not cover (colours,
    /// border): bump the version so caches redraw.
    pub fn changed(&mut self) {
        self.touch();
    }
}

fn font_metrics(font: Option<&FontDef>, size: f32) -> (f32, f32) {
    match font {
        Some(f) => {
            let s = size / f.em;
            let asc = f.ascent.map(|a| a as f32 * s).unwrap_or(size * 0.9);
            let desc = f.descent.map(|d| d as f32 * s).unwrap_or(size * 0.22);
            (asc, desc)
        }
        None => (size * 0.9, size * 0.22),
    }
}

fn normalize_newlines(s: &str) -> String {
    if !s.contains('\n') {
        return s.to_string();
    }
    s.replace("\r\n", "\r").replace('\n', "\r")
}

fn num(v: f32) -> String {
    if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v}") }
}

fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c => o.push(c),
        }
    }
    o
}

fn font_open(f: &Format) -> String {
    format!(
        "<FONT FACE=\"{}\" SIZE=\"{}\" COLOR=\"#{:06X}\" LETTERSPACING=\"{}\" KERNING=\"{}\">",
        escape(&f.font),
        num(f.size),
        f.color & 0xFF_FFFF,
        num(f.letter_spacing),
        f.kerning as u8
    )
}

/// Does a `restrict` string allow `c`? "A-Z0-9", "^abc" excludes, "\\-"
/// escapes.
pub fn restrict_allows(r: &str, c: char) -> bool {
    if r.is_empty() {
        return false;
    }
    let chars: Vec<char> = r.chars().collect();
    let mut allowed = false;
    let mut include = true;
    let mut any_include = false;
    let mut i = 0;
    let mut first = true;
    while i < chars.len() {
        let mut ch = chars[i];
        if ch == '^' {
            include = !include;
            i += 1;
            if first {
                // A leading ^ means "everything but".
                allowed = true;
            }
            first = false;
            continue;
        }
        first = false;
        if ch == '\\' && i + 1 < chars.len() {
            i += 1;
            ch = chars[i];
        }
        let (lo, hi) = if i + 2 < chars.len() && chars[i + 1] == '-' {
            let mut hi = chars[i + 2];
            let mut skip = 2;
            if hi == '\\' && i + 3 < chars.len() {
                hi = chars[i + 3];
                skip = 3;
            }
            i += skip;
            (ch, hi)
        } else {
            (ch, ch)
        };
        if include {
            any_include = true;
        }
        if c >= lo && c <= hi {
            allowed = include;
        }
        i += 1;
    }
    let _ = any_include;
    allowed
}

// ---- HTML ----

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let n = name.strip_prefix('#')?;
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(v)?
        }
    })
}

fn attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let ks = i;
        while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = s[ks..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let val = if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                i += 1;
                let vs = i;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                let v = &s[vs..i.min(s.len())];
                i += 1;
                v
            } else {
                let vs = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                &s[vs..i]
            };
            out.push((key, decode_entities(val)));
        } else if !key.is_empty() {
            out.push((key, String::new()));
        }
    }
    out
}

fn decode_entities(s: &str) -> String {
    let mut o = String::new();
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        o.push_str(&rest[..p]);
        let after = &rest[p + 1..];
        match after.find(';').filter(|&e| e <= 10).and_then(|e| entity(&after[..e]).map(|c| (c, e))) {
            Some((c, e)) => {
                o.push(c);
                rest = &after[e + 1..];
            }
            None => {
                o.push('&');
                rest = after;
            }
        }
    }
    o.push_str(rest);
    o
}

fn parse_color(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    u32::from_str_radix(h, 16).ok().map(|c| c & 0xFF_FFFF)
}

/// Parses Flash's HTML subset into chars with formats.
pub fn parse_html(src: &str, base: &Format, condense: bool) -> (Vec<char>, Vec<Format>) {
    let mut chars = Vec::new();
    let mut fmts: Vec<Format> = Vec::new();
    let mut stack: Vec<(String, Format)> = Vec::new();
    let mut cur = base.clone();
    let mut pending_break = false;
    let mut last_space = false;
    let push = |chars: &mut Vec<char>, fmts: &mut Vec<Format>, c: char, f: &Format| {
        chars.push(c);
        fmts.push(f.clone());
    };
    let mut i = 0;
    let b = src.as_bytes();
    while i < src.len() {
        let c = b[i];
        if c == b'<' {
            let Some(end) = src[i..].find('>').map(|e| i + e) else {
                break;
            };
            let tag = &src[i + 1..end];
            i = end + 1;
            if tag.starts_with('!') || tag.starts_with('?') {
                continue;
            }
            let closing = tag.starts_with('/');
            let body = tag.trim_start_matches('/').trim_end_matches('/');
            let (name, rest) = match body.find(|c: char| c.is_ascii_whitespace()) {
                Some(p) => (&body[..p], &body[p..]),
                None => (body, ""),
            };
            let name = name.to_ascii_lowercase();
            if closing {
                if let Some(pos) = stack.iter().rposition(|(n, _)| *n == name) {
                    cur = stack[pos].1.clone();
                    stack.truncate(pos);
                }
                if name == "p" || name == "li" {
                    pending_break = true;
                }
                continue;
            }
            let a = attrs(rest);
            let get = |k: &str| a.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
            match name.as_str() {
                "br" | "sbr" => {
                    if pending_break {
                        push(&mut chars, &mut fmts, '\r', &cur);
                        pending_break = false;
                    }
                    push(&mut chars, &mut fmts, '\r', &cur);
                    last_space = false;
                    continue;
                }
                "p" | "li" => {
                    if pending_break || (!chars.is_empty() && chars.last() != Some(&'\r')) {
                        push(&mut chars, &mut fmts, '\r', &cur);
                    }
                    pending_break = false;
                    stack.push((name.clone(), cur.clone()));
                    if name == "li" {
                        cur.bullet = true;
                    }
                    if let Some(al) = get("align").and_then(Align::parse) {
                        cur.align = al;
                    }
                    last_space = false;
                    continue;
                }
                _ => {}
            }
            stack.push((name.clone(), cur.clone()));
            match name.as_str() {
                "b" => cur.bold = true,
                "i" => cur.italic = true,
                "u" => cur.underline = true,
                "font" => {
                    if let Some(f) = get("face") {
                        cur.font = Rc::from(f);
                    }
                    if let Some(s) = get("size") {
                        let s = s.trim();
                        if let Ok(v) = s.trim_start_matches(['+', '-']).parse::<f32>() {
                            cur.size = if s.starts_with('+') {
                                cur.size + v
                            } else if s.starts_with('-') {
                                (cur.size - v).max(1.0)
                            } else {
                                v
                            };
                        }
                    }
                    if let Some(c) = get("color").and_then(parse_color) {
                        cur.color = c;
                    }
                    if let Some(v) = get("letterspacing").and_then(|v| v.parse().ok()) {
                        cur.letter_spacing = v;
                    }
                    if let Some(v) = get("kerning") {
                        cur.kerning = v == "1" || v.eq_ignore_ascii_case("true");
                    }
                }
                "a" => {
                    cur.url = Rc::from(get("href").unwrap_or(""));
                    cur.target = Rc::from(get("target").unwrap_or(""));
                }
                "textformat" => {
                    let n = |k: &str| get(k).and_then(|v| v.trim().parse::<f32>().ok());
                    if let Some(v) = n("leftmargin") {
                        cur.left_margin = v;
                    }
                    if let Some(v) = n("rightmargin") {
                        cur.right_margin = v;
                    }
                    if let Some(v) = n("indent") {
                        cur.indent = v;
                    }
                    if let Some(v) = n("blockindent") {
                        cur.block_indent = v;
                    }
                    if let Some(v) = n("leading") {
                        cur.leading = v;
                    }
                    if let Some(v) = get("tabstops") {
                        cur.tab_stops = v.split(',').filter_map(|x| x.trim().parse().ok()).collect::<Vec<f32>>().into();
                    }
                }
                _ => {}
            }
            continue;
        }
        // Text.
        let (ch, len) = if c == b'&' {
            match src[i + 1..].find(';').filter(|&e| e <= 10).and_then(|e| entity(&src[i + 1..i + 1 + e]).map(|ch| (ch, e + 2))) {
                Some(x) => x,
                None => ('&', 1),
            }
        } else {
            let ch = src[i..].chars().next().unwrap();
            (ch, ch.len_utf8())
        };
        i += len;
        let ch = if ch == '\n' { '\r' } else { ch };
        if condense && (ch == ' ' || ch == '\r' || ch == '\t') {
            if last_space || chars.is_empty() || chars.last() == Some(&'\r') {
                continue;
            }
            last_space = true;
            if pending_break {
                continue;
            }
            push(&mut chars, &mut fmts, ' ', &cur);
            continue;
        }
        if pending_break {
            push(&mut chars, &mut fmts, '\r', &cur);
            pending_break = false;
        }
        last_space = false;
        push(&mut chars, &mut fmts, ch, &cur);
    }
    (chars, fmts)
}

// ---- device fonts ----

struct Outline {
    d: crate::drawing::Drawing,
    s: f32,
    started: bool,
}

impl Outline {
    fn p(&self, x: f32, y: f32) -> (i32, i32) {
        ((x * self.s).round() as i32, (-y * self.s).round() as i32)
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.d.move_to(x, y);
        self.started = true;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.d.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (cx, cy) = self.p(x1, y1);
        let (x, y) = self.p(x, y);
        self.d.curve_to(cx, cy, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        // Cubic: approximate with two quadratics through the midpoint.
        let (x1, y1, x2, y2) = (x1, y1, x2, y2);
        let mx = (x1 + x2) / 2.0;
        let my = (y1 + y2) / 2.0;
        let (a, b) = self.p(x1, y1);
        let (m0, m1) = self.p(mx, my);
        self.d.curve_to(a, b, m0, m1);
        let (c, dd) = self.p(x2, y2);
        let (ex, ey) = self.p(x, y);
        self.d.curve_to(c, dd, ex, ey);
    }
    fn close(&mut self) {}
}

/// A device font from TTF bytes, in DefineFont3 units (20480 per em).
pub fn parse_device_font(id: CharacterId, name: &str, bold: bool, data: &[u8]) -> Option<FontDef> {
    let face = ttf_parser::Face::parse(data, 0).ok()?;
    let upm = face.units_per_em() as f32;
    let em = 20480.0;
    let s = em / upm;
    let mut codes: Vec<(u16, ttf_parser::GlyphId)> = Vec::new();
    if let Some(cmap) = face.tables().cmap {
        for sub in cmap.subtables {
            if !sub.is_unicode() {
                continue;
            }
            sub.codepoints(|cp| {
                if cp <= 0xFFFF {
                    if let Some(g) = sub.glyph_index(cp) {
                        codes.push((cp as u16, g));
                    }
                }
            });
        }
    }
    codes.sort_by_key(|c| c.0);
    codes.dedup_by_key(|c| c.0);
    let white = crate::drawing::solid(0xFFFFFF, 100.0);
    let mut glyphs: Vec<Rc<ShapeDef>> = Vec::with_capacity(codes.len());
    let mut advances = Vec::with_capacity(codes.len());
    for &(_, g) in &codes {
        let mut o = Outline { d: crate::drawing::Drawing::default(), s, started: false };
        o.d.begin_fill(white.clone());
        face.outline_glyph(g, &mut o);
        o.d.end_fill();
        glyphs.push(o.d.shape());
        let adv = face.glyph_hor_advance(g).unwrap_or(0) as f32 * s;
        advances.push(adv.round().clamp(-32768.0, 32767.0) as i16);
    }
    let asc = (face.ascender() as f32 * s).round().clamp(0.0, 32767.0) as i16;
    let desc = (-(face.descender() as f32) * s).round().clamp(0.0, 32767.0) as i16;
    Some(FontDef {
        id,
        version: 3,
        name: name.to_string(),
        flags: 0x80 | bold as u8,
        em,
        glyphs,
        codes: codes.iter().map(|c| c.0).collect(),
        advances,
        ascent: Some(asc),
        descent: Some(desc),
        leading: Some(0),
        kerning: Vec::new(),
    })
}

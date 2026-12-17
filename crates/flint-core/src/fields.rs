//! The player's side of text fields: device fonts, layout, bound
//! variables, focus, and editing with the mouse and keyboard.

use std::cell::Cell;
use std::rc::Rc;

use crate::display::{NodeId, NodeKind};
use crate::events::{Listeners, ScriptEvent};
use crate::text::{self, DEVICE_FILES, DEVICE_FONT_BASE, Fonts, Layout, TextField};
use crate::{Player, Request};

impl Player {
    /// A device font fetched by the page (see `Request::LoadFont`).
    pub fn add_device_font(&mut self, face: usize, data: &[u8]) {
        if face >= DEVICE_FILES.len() {
            return;
        }
        let bold = face == 1 || face == 3;
        if let Some(f) = text::parse_device_font(DEVICE_FONT_BASE + face as u32, DEVICE_FILES[face], bold, data) {
            self.device_fonts[face] = Some(Rc::new(f));
            self.font_gen = self.font_gen.wrapping_add(1);
            self.needs_draw = true;
        }
    }

    pub(crate) fn field(&self, id: NodeId) -> Option<&TextField> {
        self.tree.get(id)?.text.as_deref()
    }

    /// Mutable field access; marks the node dirty so cached ancestors redraw.
    pub(crate) fn field_mut(&mut self, id: NodeId) -> Option<&mut TextField> {
        self.tree.get(id)?.text.as_ref()?;
        self.tree.mark_dirty(id);
        self.tree.get_mut(id)?.text.as_deref_mut()
    }

    /// Lays out field `id`, asking the page for device fonts it lacks.
    pub(crate) fn field_layout(&mut self, id: NodeId) -> Option<Rc<Layout>> {
        let fonts = Fonts { lib: &self.library, device: &self.device_fonts, missing: Cell::new(0) };
        let t = self.tree.get_mut(id)?.text.as_deref_mut()?;
        let before = t.bounds;
        let l = t.layout(&fonts, self.font_gen);
        let resized = before != t.bounds;
        let missing = fonts.missing.get();
        if resized {
            self.tree.mark_dirty(id);
        }
        self.request_fonts(missing);
        Some(l)
    }

    /// Every device face is loaded.
    pub(crate) fn device_fonts_ready(&self) -> bool {
        self.device_fonts.iter().all(Option::is_some)
    }

    pub(crate) fn request_fonts(&mut self, missing: u8) {
        let new = missing & !self.fonts_requested;
        if new == 0 {
            return;
        }
        for (face, file) in DEVICE_FILES.iter().enumerate() {
            if new & 1 << face != 0 {
                self.requests.push(Request::LoadFont { face, file });
            }
        }
        self.fonts_requested |= new;
    }

    /// Shows bound variables' values in their fields (and gives a field's
    /// text to a variable that does not exist yet), once a frame.
    #[cfg(feature = "avm1")]
    pub(crate) fn sync_bound_fields(&mut self) {
        let list: Vec<(NodeId, NodeId, String)> = self
            .tree
            .ids()
            .filter_map(|id| {
                let n = self.tree.get(id)?;
                if n.script.removed {
                    return None;
                }
                let v = n.text.as_ref()?.variable.clone()?;
                #[cfg(feature = "avm2")]
                if self.legacy_bytes.is_some() {
                    let mut root = id;
                    while let Some(parent) = self.tree.get(root)?.parent {
                        root = parent;
                    }
                    if root != self.tree.root() {
                        return None;
                    }
                }
                Some((id, n.parent?, v))
            })
            .collect();
        if list.is_empty() {
            return;
        }
        let Some(mut avm) = self.avm.take() else {
            return;
        };
        for (id, parent, var) in list {
            let value = avm.clip_var_string(self, crate::avm::pack(parent), &var);
            let Some(cur) = self.field(id) else {
                continue;
            };
            if value.is_some() && cur.var_text == value || value.is_none() && cur.var_text.is_some() {
                continue;
            }
            let Some(t) = self.field_mut(id) else {
                continue;
            };
            match value {
                Some(v) => {
                    if t.var_text.as_deref() != Some(v.as_str()) {
                        if t.html {
                            t.set_html(&v);
                        } else {
                            t.set_text(&v);
                        }
                        t.var_text = Some(v);
                    }
                }
                None if t.var_text.is_none() => {
                    let text = if t.html { t.html_text() } else { t.text() };
                    t.var_text = Some(text.clone());
                    if !text.is_empty() {
                        avm.set_clip_var(self, crate::avm::pack(parent), &var, &text);
                    }
                }
                None => {}
            }
        }
        self.report_errors(&mut avm);
        self.avm = Some(avm);
    }

    #[cfg(not(feature = "avm1"))]
    pub(crate) fn sync_bound_fields(&mut self) {}

    /// After typing: the bound variable, then onChanged.
    fn field_edited(&mut self, id: NodeId) {
        #[cfg(feature = "avm1")]
        {
            let bound = self.tree.get(id).and_then(|n| Some((n.parent?, n.text.as_ref()?.variable.clone()?)));
            if let Some((parent, var)) = bound {
                let text = match self.field(id) {
                    Some(t) if t.html => t.html_text(),
                    Some(t) => t.text(),
                    None => return,
                };
                if let Some(t) = self.field_mut(id) {
                    t.var_text = Some(text.clone());
                }
                if let Some(mut avm) = self.avm.take() {
                    avm.set_clip_var(self, crate::avm::pack(parent), &var, &text);
                    self.report_errors(&mut avm);
                    self.avm = Some(avm);
                }
            }
        }
        self.script_events.push(ScriptEvent::Method { node: id, name: "onChanged", unload: false });
        if let Some(l) = self.field_layout(id) {
            if let Some(t) = self.field_mut(id) {
                t.scroll_to_caret(&l);
            }
        }
    }

    pub(crate) fn focused_field(&self) -> Option<NodeId> {
        self.focus.filter(|f| self.tree.get(*f).is_some_and(|n| !n.script.removed && n.text.is_some()))
    }

    /// Moves keyboard focus (`None` clears it), firing the focus events.
    pub(crate) fn set_field_focus(&mut self, to: Option<NodeId>) {
        let old = self.focused_field();
        if old == to {
            return;
        }
        self.focus = to;
        // The caret and selection highlight are drawn from the focus.
        self.needs_draw = true;
        if let Some(o) = old {
            self.script_events.push(ScriptEvent::Method { node: o, name: "onKillFocus", unload: false });
        }
        if let Some(n) = to {
            self.script_events.push(ScriptEvent::Method { node: n, name: "onSetFocus", unload: false });
        }
        self.script_events.push(ScriptEvent::Broadcast { to: Listeners::Selection, name: "onSetFocus" });
    }

    /// The topmost selectable or input field under stage point (x, y),
    /// twips.
    fn pick_field(&self, id: NodeId, x: f32, y: f32) -> Option<NodeId> {
        let n = self.tree.get(id)?;
        if !n.visible || n.script.is_mask {
            return None;
        }
        let (lx, ly) = n.matrix.invert()?.apply(x, y);
        match n.kind {
            NodeKind::EditText(_) => {
                let t = n.text.as_ref()?;
                let b = t.bounds;
                (lx >= b.x0 && lx <= b.x1 && ly >= b.y0 && ly <= b.y1 && (t.selectable || t.input)).then_some(id)
            }
            NodeKind::Clip(_) => n.kids().rev().find_map(|c| self.pick_field(c, lx, ly)),
            _ => None,
        }
    }

    /// The point in field `id`'s own twips.
    fn field_point(&self, id: NodeId) -> Option<(f32, f32)> {
        let inv = self.world_matrix(id).invert()?;
        Some(inv.apply(self.mouse.0 * 20.0, self.mouse.1 * 20.0))
    }

    /// Mouse down not taken by a button: focus a field (placing the caret)
    /// or clear focus.
    pub(crate) fn field_mouse_down(&mut self) {
        let (x, y) = (self.mouse.0 * 20.0, self.mouse.1 * 20.0);
        let root = self.tree.root();
        let hit = self.pick_field(root, x, y);
        self.set_field_focus(hit);
        let Some(id) = hit else {
            return;
        };
        let Some(l) = self.field_layout(id) else {
            return;
        };
        let Some((px, py)) = self.field_point(id) else {
            return;
        };
        let shift = self.keys[16];
        if let Some(t) = self.field_mut(id) {
            let i = t.hit_char(&l, px, py);
            t.move_caret(i, shift);
        }
        self.selecting = true;
    }

    pub(crate) fn field_mouse_move(&mut self) {
        if !self.selecting || !self.mouse_down {
            return;
        }
        let Some(id) = self.focused_field() else {
            return;
        };
        let Some(l) = self.field_layout(id) else {
            return;
        };
        let Some((px, py)) = self.field_point(id) else {
            return;
        };
        if let Some(t) = self.field_mut(id) {
            if t.selectable {
                let i = t.hit_char(&l, px, py);
                t.move_caret(i, true);
            }
        }
    }

    pub(crate) fn field_mouse_up(&mut self) {
        self.selecting = false;
    }

    /// Editing keys for the focused field. `code` is the Flash key code,
    /// `ch` the typed character (0 for none).
    pub(crate) fn field_key_down(&mut self, code: u8, ch: u32) {
        let Some(id) = self.focused_field() else {
            return;
        };
        let Some(l) = self.field_layout(id) else {
            return;
        };
        let shift = self.keys[16];
        let ctrl = self.keys[17];
        let Some(t) = self.field_mut(id) else {
            return;
        };
        let input = t.input;
        let caret = t.sel.1;
        let mut edited = false;
        match code {
            37 => {
                let to = if ctrl { t.word_left(caret) } else if !shift && t.sel.0 != t.sel.1 { t.selection().0 } else { caret.saturating_sub(1) };
                t.move_caret(to, shift);
            }
            39 => {
                let to = if ctrl { t.word_right(caret) } else if !shift && t.sel.0 != t.sel.1 { t.selection().1 } else { caret + 1 };
                t.move_caret(to, shift);
            }
            38 | 40 => {
                let line = l.char_line.get(caret).copied().unwrap_or(0) as i64 + if code == 38 { -1 } else { 1 };
                if line >= 0 && (line as usize) < l.lines.len() {
                    let ln = l.lines[line as usize];
                    let x = l.char_x.get(caret).copied().unwrap_or(0.0);
                    let mut to = ln.start;
                    for i in ln.start..=ln.end {
                        if l.char_x.get(i).copied().unwrap_or(0.0) <= x {
                            to = i;
                        }
                    }
                    let to = if ln.end > ln.start && to == ln.end && line as usize + 1 < l.lines.len() { ln.end.saturating_sub(1).max(ln.start) } else { to };
                    t.move_caret(to, shift);
                }
            }
            36 => {
                let to = if ctrl { 0 } else { l.lines.get(l.char_line.get(caret).copied().unwrap_or(0) as usize).map(|x| x.start).unwrap_or(0) };
                t.move_caret(to, shift);
            }
            35 => {
                let to = if ctrl {
                    t.len()
                } else {
                    let ln = l.lines.get(l.char_line.get(caret).copied().unwrap_or(0) as usize).copied().unwrap_or_default();
                    let mut e = ln.end;
                    if e > ln.start && e <= t.len() && e < t.len() + 1 && t.text().chars().nth(e.saturating_sub(1)) == Some(' ') && ln.end < t.len() {
                        e -= 1;
                    }
                    e
                };
                t.move_caret(to, shift);
            }
            8 if input => edited = t.delete(false),
            46 if input => edited = t.delete(true),
            13 if input => {
                if t.multiline {
                    edited = t.type_text("\r");
                }
            }
            _ => {
                if ctrl && (ch == 'a' as u32 || ch == 'A' as u32) {
                    t.select_all();
                } else if input && !ctrl && ch >= 32 && ch != 127 {
                    if let Some(c) = char::from_u32(ch) {
                        edited = t.type_text(&c.to_string());
                    }
                }
            }
        }
        if edited {
            self.field_edited(id);
        } else if let Some(l2) = self.field_layout(id) {
            if let Some(t) = self.field_mut(id) {
                t.scroll_to_caret(&l2);
            }
        }
    }

    /// Text pasted into the focused input field.
    pub fn paste_text(&mut self, s: &str) {
        let Some(id) = self.focused_field() else {
            return;
        };
        let edited = match self.field_mut(id) {
            Some(t) if t.input => t.type_text(s),
            _ => false,
        };
        if edited {
            self.field_edited(id);
            self.run_scripts();
        }
    }

    /// The focused field's selected text (for copy).
    pub fn selected_text(&self) -> Option<String> {
        let t = self.field(self.focused_field()?)?;
        if t.password {
            return None;
        }
        let (b, e) = t.selection();
        (b < e).then(|| t.text().chars().skip(b).take(e - b).collect())
    }

    /// Cuts the selection of the focused input field.
    pub fn cut_selection(&mut self) -> Option<String> {
        let id = self.focused_field()?;
        let s = self.selected_text()?;
        let edited = match self.field_mut(id) {
            Some(t) if t.input => t.delete(false),
            _ => false,
        };
        if edited {
            self.field_edited(id);
            self.run_scripts();
        }
        Some(s)
    }

    /// Whether an input field has focus (the page then routes typing and
    /// paste to the player).
    pub fn text_input_focused(&self) -> bool {
        self.focused_field().and_then(|f| self.field(f)).is_some_and(|t| t.input)
    }

    /// Is the mouse over an input or selectable field (I-beam cursor)?
    pub(crate) fn over_field(&self) -> bool {
        let root = self.tree.root();
        self.pick_field(root, self.mouse.0 * 20.0, self.mouse.1 * 20.0)
            .and_then(|f| self.field(f))
            .is_some_and(|t| t.input || t.selectable)
    }
}

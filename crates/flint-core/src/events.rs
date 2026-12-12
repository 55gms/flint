//! Script events (what the frame cycle and input hand the VM), clip event
//! flags, and mouse and keyboard input: picking, button states, rollover,
//! press and release, key presses.

use crate::display::{BUTTON_DOWN, BUTTON_OVER, BUTTON_UP, NodeId, NodeKind};
use crate::library::{ActionRef, Character};
use crate::timeline::ClipActionRef;
use crate::Player;

/// Which built-in broadcaster a broadcast goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listeners {
    Key,
    Mouse,
    Stage,
    Selection,
}

/// Work for the script engine, in the order it must run.
#[derive(Debug, Clone)]
pub enum ScriptEvent {
    /// A display object was created by a timeline or button: its script
    /// object, registered class and initialize/construct clip events.
    Created { node: NodeId, init: Vec<ActionRef>, construct: Vec<ActionRef> },
    /// DoInitAction.
    Init { node: NodeId, actions: ActionRef },
    /// Frame actions, onClipEvent blocks and button actions, run with
    /// `node` as the target.
    Actions { node: NodeId, actions: Vec<ActionRef>, unload: bool },
    /// A handler method on the node's object.
    Method { node: NodeId, name: &'static str, unload: bool },
    /// Key/Mouse/Stage listeners.
    Broadcast { to: Listeners, name: &'static str },
}

/// CLIPEVENTFLAGS bits (little-endian u32).
pub mod flags {
    pub const LOAD: u32 = 0x01;
    pub const ENTER_FRAME: u32 = 0x02;
    pub const UNLOAD: u32 = 0x04;
    pub const MOUSE_MOVE: u32 = 0x08;
    pub const MOUSE_DOWN: u32 = 0x10;
    pub const MOUSE_UP: u32 = 0x20;
    pub const KEY_DOWN: u32 = 0x40;
    pub const KEY_UP: u32 = 0x80;
    pub const DATA: u32 = 0x100;
    pub const INITIALIZE: u32 = 0x200;
    pub const PRESS: u32 = 0x400;
    pub const RELEASE: u32 = 0x800;
    pub const RELEASE_OUTSIDE: u32 = 0x1000;
    pub const ROLL_OVER: u32 = 0x2000;
    pub const ROLL_OUT: u32 = 0x4000;
    pub const DRAG_OVER: u32 = 0x8000;
    pub const DRAG_OUT: u32 = 0x1_0000;
    pub const KEY_PRESS: u32 = 0x2_0000;
    pub const CONSTRUCT: u32 = 0x4_0000;
    /// The events that make a clip behave as a button.
    pub const BUTTON: u32 = PRESS | RELEASE | RELEASE_OUTSIDE | ROLL_OVER | ROLL_OUT | DRAG_OVER | DRAG_OUT;
}

/// BUTTONCONDACTION condition bits.
pub mod cond {
    pub const IDLE_TO_OVER_UP: u16 = 0x01;
    pub const OVER_UP_TO_IDLE: u16 = 0x02;
    pub const OVER_UP_TO_OVER_DOWN: u16 = 0x04;
    pub const OVER_DOWN_TO_OVER_UP: u16 = 0x08;
    pub const OVER_DOWN_TO_OUT_DOWN: u16 = 0x10;
    pub const OUT_DOWN_TO_OVER_DOWN: u16 = 0x20;
    pub const OUT_DOWN_TO_IDLE: u16 = 0x40;
    pub const IDLE_TO_OVER_DOWN: u16 = 0x80;
    pub const OVER_DOWN_TO_IDLE: u16 = 0x100;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipEvent {
    Load,
    EnterFrame,
    Unload,
    MouseMove,
    MouseDown,
    MouseUp,
    KeyDown,
    KeyUp,
    Data,
    Initialize,
    Construct,
    Press,
    Release,
    ReleaseOutside,
    RollOver,
    RollOut,
    DragOver,
    DragOut,
    /// A key press with its button key code.
    KeyPress(u8),
}

impl ClipEvent {
    pub fn flag(self) -> u32 {
        use flags::*;
        match self {
            ClipEvent::Load => LOAD,
            ClipEvent::EnterFrame => ENTER_FRAME,
            ClipEvent::Unload => UNLOAD,
            ClipEvent::MouseMove => MOUSE_MOVE,
            ClipEvent::MouseDown => MOUSE_DOWN,
            ClipEvent::MouseUp => MOUSE_UP,
            ClipEvent::KeyDown => KEY_DOWN,
            ClipEvent::KeyUp => KEY_UP,
            ClipEvent::Data => DATA,
            ClipEvent::Initialize => INITIALIZE,
            ClipEvent::Construct => CONSTRUCT,
            ClipEvent::Press => PRESS,
            ClipEvent::Release => RELEASE,
            ClipEvent::ReleaseOutside => RELEASE_OUTSIDE,
            ClipEvent::RollOver => ROLL_OVER,
            ClipEvent::RollOut => ROLL_OUT,
            ClipEvent::DragOver => DRAG_OVER,
            ClipEvent::DragOut => DRAG_OUT,
            ClipEvent::KeyPress(_) => KEY_PRESS,
        }
    }

    pub fn matches(self, a: &ClipActionRef) -> bool {
        if a.events & self.flag() == 0 {
            return false;
        }
        match self {
            ClipEvent::KeyPress(k) => a.key_code == Some(k),
            _ => true,
        }
    }

    /// The handler method scripts set (onEnterFrame …).
    pub fn method(self) -> Option<&'static str> {
        Some(match self {
            ClipEvent::Load => "onLoad",
            ClipEvent::EnterFrame => "onEnterFrame",
            ClipEvent::Unload => "onUnload",
            ClipEvent::MouseMove => "onMouseMove",
            ClipEvent::MouseDown => "onMouseDown",
            ClipEvent::MouseUp => "onMouseUp",
            ClipEvent::Data => "onData",
            ClipEvent::Press => "onPress",
            ClipEvent::Release => "onRelease",
            ClipEvent::ReleaseOutside => "onReleaseOutside",
            ClipEvent::RollOver => "onRollOver",
            ClipEvent::RollOut => "onRollOut",
            ClipEvent::DragOver => "onDragOver",
            ClipEvent::DragOut => "onDragOut",
            // Key methods fire only on the focused clip (not modelled).
            _ => return None,
        })
    }
}

/// A Flash key code (`Key.getCode`) to the code a button's keyPress
/// condition and onClipEvent(keyPress) use.
pub fn button_key_code(code: u8, ch: u32) -> Option<u8> {
    Some(match code {
        37 => 1,
        39 => 2,
        36 => 3,
        35 => 4,
        45 => 5,
        46 => 6,
        8 => 8,
        13 => 13,
        38 => 14,
        40 => 15,
        33 => 16,
        34 => 17,
        9 => 18,
        27 => 19,
        _ if (32..127).contains(&ch) => ch as u8,
        _ => return None,
    })
}

impl Player {
    /// All clips in display order for a broadcast clip event: children
    /// before their parent, topmost first (as Flash dispatches them).
    fn broadcast_order(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        fn walk(p: &Player, id: NodeId, out: &mut Vec<NodeId>) {
            let kids: Vec<NodeId> = p.tree.children(id).collect();
            for k in kids.into_iter().rev() {
                walk(p, k, out);
            }
            if matches!(p.tree.get(id).map(|n| n.kind), Some(NodeKind::Clip(_))) {
                out.push(id);
            }
        }
        walk(self, self.tree.root(), &mut out);
        out
    }

    fn broadcast_clip_event(&mut self, ev: ClipEvent) {
        for id in self.broadcast_order() {
            self.ctx().clip_event(id, ev);
        }
    }

    /// Does this clip act as a button (button handlers set, enabled)?
    fn clip_is_button(&mut self, id: NodeId) -> bool {
        let Some(n) = self.tree.get(id) else {
            return false;
        };
        if n.script.disabled {
            return false;
        }
        if n.script.clip_actions.as_ref().is_some_and(|c| c.iter().any(|a| a.events & flags::BUTTON != 0)) {
            return true;
        }
        self.script_clip_is_button(id)
    }

    #[cfg(feature = "avm1")]
    fn hit_area(&mut self, id: NodeId) -> Option<NodeId> {
        self.script_hit_area(id)
    }

    #[cfg(not(feature = "avm1"))]
    fn hit_area(&mut self, _id: NodeId) -> Option<NodeId> {
        None
    }

    /// The topmost button or button-like clip under stage point (x, y)
    /// (twips).
    pub fn pick(&mut self, x: f32, y: f32) -> Option<NodeId> {
        let root = self.tree.root();
        self.pick_in(root, x, y)
    }

    fn pick_in(&mut self, id: NodeId, x: f32, y: f32) -> Option<NodeId> {
        let n = self.tree.get(id)?;
        if !n.visible || n.script.is_mask {
            return None;
        }
        let inv = n.matrix.invert()?;
        let (lx, ly) = inv.apply(x, y);
        let kind = n.kind;
        if let Some(m) = n.script.masked_by {
            let wm = self.world_matrix(m);
            let pm = match self.tree.get(id).and_then(|n| n.parent) {
                Some(p) => self.world_matrix(p),
                None => crate::geom::Matrix::IDENTITY,
            };
            // Point back to stage space, then into the mask's.
            let (sx, sy) = pm.apply(x, y);
            let mask_hit = match wm.invert() {
                Some(mi) => {
                    let (mx, my) = mi.apply(sx, sy);
                    crate::hit::local_hit(&self.tree, &self.library, m, mx, my, false)
                }
                None => false,
            };
            if !mask_hit {
                return None;
            }
        }
        match kind {
            NodeKind::Button(_) => {
                let enabled = !self.tree.get(id)?.script.disabled;
                if enabled && crate::hit::local_hit(&self.tree, &self.library, id, lx, ly, true) {
                    return Some(id);
                }
                None
            }
            NodeKind::Clip(_) => {
                // A button-mode clip picks itself when its hitArea clip (or,
                // without one, its own shape) is under the point; otherwise
                // its children may still pick, as in Flash Player.
                if id != self.tree.root() && self.clip_is_button(id) {
                    let hit = match self.hit_area(id) {
                        Some(area) => {
                            let (sx, sy) = match self.tree.get(id).and_then(|n| n.parent) {
                                Some(p) => self.world_matrix(p).apply(x, y),
                                None => (x, y),
                            };
                            match self.world_matrix(area).invert() {
                                Some(mi) => {
                                    let (ax, ay) = mi.apply(sx, sy);
                                    crate::hit::local_hit(&self.tree, &self.library, area, ax, ay, false)
                                }
                                None => false,
                            }
                        }
                        None => crate::hit::local_hit(&self.tree, &self.library, id, lx, ly, true),
                    };
                    if hit {
                        return Some(id);
                    }
                }
                let kids: Vec<(NodeId, Option<i32>, i32)> = self
                    .tree
                    .get(id)?
                    .kids()
                    .filter_map(|c| self.tree.get(c).map(|cn| (c, cn.clip_depth, cn.depth)))
                    .collect();
                // Masks: which depth ranges are masked away at this point.
                let mut blocked: Vec<(i32, i32)> = Vec::new();
                for (c, clip, depth) in &kids {
                    if let Some(cd) = clip {
                        if !crate::hit::node_hit(&self.tree, &self.library, *c, lx, ly, true, false) {
                            blocked.push((*depth, *cd));
                        }
                    }
                }
                for (c, clip, depth) in kids.into_iter().rev() {
                    if clip.is_some() || blocked.iter().any(|(lo, hi)| depth > *lo && depth <= *hi) {
                        continue;
                    }
                    if let Some(hit) = self.pick_in(c, lx, ly) {
                        return Some(hit);
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// The matrix from a node's coordinates to the stage (twips).
    pub fn world_matrix(&self, id: NodeId) -> crate::geom::Matrix {
        let mut m = crate::geom::Matrix::IDENTITY;
        let mut cur = Some(id);
        while let Some(c) = cur {
            match self.tree.get(c) {
                Some(n) => {
                    m = n.inner_matrix().mul(&m);
                    cur = n.parent;
                }
                None => break,
            }
        }
        m
    }

    /// Runs a button's or button-like clip's transition: its state, its
    /// condition actions or clip events, and the handler method.
    fn button_event(&mut self, id: NodeId, ev: ClipEvent, condition: u16) {
        let Some(n) = self.tree.get(id) else {
            return;
        };
        match n.kind {
            NodeKind::Button(b) => {
                let state = match ev {
                    ClipEvent::RollOver | ClipEvent::Release | ClipEvent::DragOut => BUTTON_OVER,
                    ClipEvent::Press | ClipEvent::DragOver => BUTTON_DOWN,
                    _ => BUTTON_UP,
                };
                let parent = n.parent;
                let def = match self.library.get(b) {
                    Some(Character::Button(d)) => Some(d.clone()),
                    _ => None,
                };
                if let Some(def) = def {
                    let from = n.script.button_state;
                    if from != state {
                        self.ctx().build_button(id, b, state);
                        self.button_sound(id, b, from, state);
                    }
                    let blocks: Vec<ActionRef> =
                        def.actions.iter().filter(|(c, _)| c & condition != 0).map(|(_, a)| *a).collect();
                    if let (Some(p), false) = (parent, blocks.is_empty()) {
                        self.script_events.push(ScriptEvent::Actions { node: p, actions: blocks, unload: false });
                    }
                }
                if self.version() >= 6 {
                    if let Some(m) = ev.method() {
                        self.script_events.push(ScriptEvent::Method { node: id, name: m, unload: false });
                    }
                }
            }
            NodeKind::Clip(_) => {
                // Clips in button mode show their _up/_over/_down frames.
                let label = match ev {
                    ClipEvent::RollOut | ClipEvent::ReleaseOutside => Some("_up"),
                    ClipEvent::RollOver | ClipEvent::Release | ClipEvent::DragOut => Some("_over"),
                    ClipEvent::Press | ClipEvent::DragOver => Some("_down"),
                    _ => None,
                };
                if let Some(l) = label {
                    if let Some(f) = self.frame_of_label(id, l) {
                        self.ctx().goto(id, f, false);
                    }
                }
                self.ctx().clip_event(id, ev);
            }
            _ => {}
        }
    }

    /// The frame number of a label in a clip's timeline.
    pub fn frame_of_label(&self, id: NodeId, label: &str) -> Option<u16> {
        let NodeKind::Clip(st) = self.tree.get(id)?.kind else {
            return None;
        };
        let labels = if st.sprite == 0 {
            &self.root.labels
        } else {
            match self.library.get(st.sprite) {
                Some(Character::Sprite(s)) => &s.labels,
                _ => return None,
            }
        };
        labels.iter().find(|(_, l)| l.eq_ignore_ascii_case(label)).map(|(f, _)| *f)
    }

    /// Recomputes what is under the mouse and fires roll and drag events.
    fn update_hover(&mut self) {
        let (x, y) = (self.mouse.0 * 20.0, self.mouse.1 * 20.0);
        let now = self.pick(x, y);
        let old = self.hover.filter(|h| self.tree.get(*h).is_some_and(|n| !n.script.removed));
        // Also drops a hovered object that went away: left in place, it
        // would take the next press from whatever is really there.
        self.hover = now;
        if now == old {
            return;
        }
        match self.pressed {
            Some(p) if self.mouse_down => {
                if old == Some(p) {
                    self.button_event(p, ClipEvent::DragOut, cond::OVER_DOWN_TO_OUT_DOWN);
                }
                if now == Some(p) {
                    self.button_event(p, ClipEvent::DragOver, cond::OUT_DOWN_TO_OVER_DOWN);
                }
            }
            _ => {
                if let Some(o) = old {
                    self.button_event(o, ClipEvent::RollOut, cond::OVER_UP_TO_IDLE);
                }
                if let Some(n) = now {
                    self.button_event(n, ClipEvent::RollOver, cond::IDLE_TO_OVER_UP);
                }
            }
        }
    }

    /// Each frame, a still mouse picks again: a button that slides in under
    /// the pointer gets its rollOver, and one that slides away its rollOut,
    /// without the mouse moving.
    pub(crate) fn frame_hover(&mut self) {
        if !self.mouse_seen || !self.started {
            return;
        }
        self.update_hover();
        self.run_scripts();
    }

    /// The mouse moved to stage pixel (x, y).
    pub fn mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.mouse_seen = true;
        if !self.started {
            return;
        }
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return crate::avm2::mouse_move(self);
        }
        self.update_drag();
        self.field_mouse_move();
        self.broadcast_clip_event(ClipEvent::MouseMove);
        self.script_events.push(ScriptEvent::Broadcast { to: Listeners::Mouse, name: "onMouseMove" });
        self.update_hover();
        self.run_scripts();
    }

    pub fn mouse_down(&mut self) {
        if !self.started {
            return;
        }
        self.mouse_down = true;
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return crate::avm2::mouse_down(self);
        }
        self.broadcast_clip_event(ClipEvent::MouseDown);
        self.script_events.push(ScriptEvent::Broadcast { to: Listeners::Mouse, name: "onMouseDown" });
        self.update_hover();
        if let Some(h) = self.hover {
            self.pressed = Some(h);
            self.button_event(h, ClipEvent::Press, cond::OVER_UP_TO_OVER_DOWN);
        } else {
            self.field_mouse_down();
        }
        self.run_scripts();
    }

    pub fn mouse_up(&mut self) {
        if !self.started {
            return;
        }
        self.mouse_down = false;
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return crate::avm2::mouse_up(self);
        }
        self.field_mouse_up();
        self.broadcast_clip_event(ClipEvent::MouseUp);
        self.script_events.push(ScriptEvent::Broadcast { to: Listeners::Mouse, name: "onMouseUp" });
        if let Some(p) = self.pressed.take() {
            if self.tree.get(p).is_some_and(|n| !n.script.removed) {
                if self.hover == Some(p) {
                    self.button_event(p, ClipEvent::Release, cond::OVER_DOWN_TO_OVER_UP);
                } else {
                    self.button_event(p, ClipEvent::ReleaseOutside, cond::OUT_DOWN_TO_IDLE);
                }
            }
        }
        self.hover = None;
        self.update_hover();
        self.run_scripts();
    }

    /// A key went down: `code` is the Flash key code, `ch` the character.
    pub fn key_down(&mut self, code: u8, ch: u32) {
        self.keys[code as usize] = true;
        self.last_key = (code, ch);
        if !self.started {
            return;
        }
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return crate::avm2::key(self, code, ch, true);
        }
        self.field_key_down(code, ch);
        self.broadcast_clip_event(ClipEvent::KeyDown);
        self.script_events.push(ScriptEvent::Broadcast { to: Listeners::Key, name: "onKeyDown" });
        if let Some(k) = button_key_code(code, ch) {
            self.broadcast_clip_event(ClipEvent::KeyPress(k));
            self.button_key_press(k);
        }
        self.run_scripts();
    }

    pub fn key_up(&mut self, code: u8, ch: u32) {
        self.keys[code as usize] = false;
        self.last_key = (code, ch);
        if !self.started {
            return;
        }
        #[cfg(feature = "avm2")]
        if self.as3.is_some() {
            return crate::avm2::key(self, code, ch, false);
        }
        self.broadcast_clip_event(ClipEvent::KeyUp);
        self.script_events.push(ScriptEvent::Broadcast { to: Listeners::Key, name: "onKeyUp" });
        self.run_scripts();
    }

    /// Buttons with a keyPress condition for this key run its actions.
    fn button_key_press(&mut self, key: u8) {
        let ids: Vec<NodeId> = self.tree.ids().collect();
        for id in ids {
            let Some(n) = self.tree.get(id) else {
                continue;
            };
            if n.script.removed || n.script.disabled {
                continue;
            }
            let NodeKind::Button(b) = n.kind else {
                continue;
            };
            let Some(Character::Button(def)) = self.library.get(b) else {
                continue;
            };
            let blocks: Vec<ActionRef> =
                def.actions.iter().filter(|(c, _)| ((c >> 9) & 0x7f) as u8 == key).map(|(_, a)| *a).collect();
            if let (Some(p), false) = (n.parent, blocks.is_empty()) {
                self.script_events.push(ScriptEvent::Actions { node: p, actions: blocks, unload: false });
            }
        }
    }

    /// Moves the dragged clip with the mouse.
    pub(crate) fn update_drag(&mut self) {
        let Some(d) = self.drag else {
            return;
        };
        let Some(n) = self.tree.get(d.node) else {
            self.drag = None;
            return;
        };
        let parent = n.parent;
        let pm = parent.map(|p| self.world_matrix(p)).unwrap_or(crate::geom::Matrix::IDENTITY);
        let Some(inv) = pm.invert() else {
            return;
        };
        let (mut x, mut y) = inv.apply(self.mouse.0 * 20.0, self.mouse.1 * 20.0);
        if !d.lock_center {
            x += d.offset.0;
            y += d.offset.1;
        }
        if let Some((l, t, r, b)) = d.rect {
            x = x.clamp(l.min(r), l.max(r));
            y = y.clamp(t.min(b), t.max(b));
        }
        if let Some(n) = self.tree.get_mut(d.node) {
            if n.matrix.tx != x || n.matrix.ty != y {
                n.matrix.tx = x;
                n.matrix.ty = y;
                n.script.transformed = true;
                self.tree.mark_dirty(d.node);
            }
        }
    }

    /// The CSS cursor the page should show.
    pub fn cursor(&self) -> &'static str {
        #[cfg(feature = "avm2")]
        if let Some(s) = &self.as3 {
            return crate::avm2::cursor(self, s);
        }
        match self.hover {
            Some(_) => "pointer",
            None if self.over_field() => "text",
            None => "default",
        }
    }
}

/// startDrag state.
#[derive(Debug, Clone, Copy)]
pub struct Drag {
    pub node: NodeId,
    pub lock_center: bool,
    /// Twips from the mouse to the clip's origin when the drag started.
    pub offset: (f32, f32),
    /// Constraint (left, top, right, bottom) in the parent's twips.
    pub rect: Option<(f32, f32, f32, f32)>,
}

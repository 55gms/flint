//! AS3 pointer targeting, focus and keyboard input.
use super::{State, events, frame, pl, st};
use crate::display::{NodeId, NodeKind};
use crate::events::ScriptEvent;
use crate::{Player, hit};
use flint_avm2::{Cx, Value};

#[derive(Default)]
pub struct Input {
    pub hidden: bool,
    pub cursor: String,
    last_click: Option<(NodeId, f64)>,
}

fn chain(p: &Player, mut id: Option<NodeId>) -> Vec<NodeId> {
    let mut path = Vec::new();
    while let Some(i) = id {
        let Some(node) = p.tree.get(i) else { break };
        path.push(i);
        id = node.parent;
    }
    path
}

fn world_hit(p: &Player, id: NodeId) -> bool {
    let Some(inv) = p.world_matrix(id).invert() else {
        return false;
    };
    let (x, y) = inv.apply(p.mouse.0 * 20., p.mouse.1 * 20.);
    hit::local_hit(&p.tree, &p.library, id, x, y, false)
}

// A shape or a disabled child can contribute to its parent's hit area
// without being an event target itself.
fn pick(p: &Player, id: NodeId, x: f32, y: f32) -> Option<NodeId> {
    let n = p.tree.get(id)?;
    let a = p.a3(id)?;
    if !n.visible || n.script.is_mask || n.script.masked_by.is_some_and(|m| !world_hit(p, m)) {
        return None;
    }
    let (x, y) = n.inner_matrix().invert()?.apply(x, y);
    if n.scroll.is_some_and(|r| x < r.x0 || x > r.x1 || y < r.y0 || y > r.y1) {
        return None;
    }
    let enabled = !a.mouse_off && !n.script.disabled && a.obj.is_some();
    if a.legacy {
        return hit::local_hit(&p.tree, &p.library, id, x, y, false).then_some(id).filter(|_| enabled);
    }
    let hit = match n.kind {
        NodeKind::Clip(_) if !a.shape => {
            let mut blocked = Vec::new();
            for k in n.kids() {
                let Some(child) = p.tree.get(k) else { continue };
                if let Some(end) = child.clip_depth {
                    if !hit::node_hit(&p.tree, &p.library, k, x, y, true, false) {
                        blocked.push((child.depth, end));
                    }
                }
            }
            // Artwork can give its container a hit, but has no target of
            // its own. Keep looking for an interactive sibling underneath.
            let mut child_hit = false;
            for k in n.kids().rev() {
                let Some(child) = p.tree.get(k) else { continue };
                if child.clip_depth.is_some()
                    || blocked.iter().any(|&(start, end)| child.depth > start && child.depth <= end)
                {
                    continue;
                }
                if let Some(target) = pick(p, k, x, y) {
                    if !a.kids_off && target != id {
                        return Some(target);
                    }
                    child_hit = true;
                    if a.kids_off {
                        break;
                    }
                }
            }
            if let Some(area) = a.hit_area {
                world_hit(p, area)
            } else {
                child_hit || n.script.drawing.as_ref().is_some_and(|d| hit::shape_hit(&d.current(), x, y))
            }
        }
        NodeKind::Button(_) if enabled => a.states[3].map_or_else(
            || hit::local_hit(&p.tree, &p.library, id, x, y, true),
            |state| hit::node_hit(&p.tree, &p.library, state, x, y, true, false),
        ),
        NodeKind::EditText(_) if enabled => hit::local_hit(&p.tree, &p.library, id, x, y, true),
        _ => {
            return hit::local_hit(&p.tree, &p.library, id, x, y, true)
                .then_some(n.parent?)
                .filter(|_| n.visible);
        }
    };
    if !hit {
        return None;
    }
    if enabled { Some(id) } else { n.parent }
}

fn pointer(cx: &mut Cx, id: NodeId, ty: &str, related: Option<NodeId>, bubbles: bool) {
    let p = pl(cx);
    let Some(target) = p.obj(id) else { return };
    let (x, y) = p.mouse;
    let (lx, ly) = p.world_matrix(id).invert().map_or((0., 0.), |m| m.apply(x * 20., y * 20.));
    let args = [
        bubbles.into(),
        false.into(),
        (lx as f64 / 20.).into(),
        (ly as f64 / 20.).into(),
        related.and_then(|i| p.obj(i)).into(),
        p.keys[17].into(),
        p.keys[18].into(),
        p.keys[16].into(),
        p.mouse_down.into(),
        0.into(),
        false.into(),
        0.into(),
        0.into(),
        (x as f64).into(),
        (y as f64).into(),
    ];
    events::fire(cx, &Value::Obj(target), "MouseEvent", ty, &args);
}

fn button(p: &mut Player, id: NodeId, state: usize) {
    if matches!(p.tree.get(id).map(|n| n.kind), Some(NodeKind::Button(_))) {
        frame::set_button_state(p, id, state);
    }
}

fn hover(cx: &mut Cx) -> NodeId {
    let stage = st(cx).stage;
    let p = pl(cx);
    let id = pick(p, stage, p.mouse.0 * 20., p.mouse.1 * 20.).unwrap_or(stage);
    let old = p.hover.replace(id);
    if old != Some(id) {
        let mut leaving = chain(p, old);
        let mut entering = chain(p, Some(id));
        while !leaving.is_empty() && leaving.last() == entering.last() {
            leaving.pop();
            entering.pop();
        }
        if let Some(o) = old {
            button(p, o, 0);
            pointer(cx, o, "mouseOut", Some(id), true);
        }
        for o in leaving {
            pointer(cx, o, "rollOut", Some(id), false);
        }
        for i in entering.into_iter().rev() {
            pointer(cx, i, "rollOver", old, false);
        }
        let state = if pl(cx).pressed == Some(id) { 2 } else { 1 };
        button(pl(cx), id, state);
        pointer(cx, id, "mouseOver", old, true);
    }
    id
}

pub(crate) fn refresh(p: &mut Player) {
    if p.mouse_seen {
        p.with_vm(hover);
    }
}
pub(crate) fn mouse_move(p: &mut Player) {
    super::legacy::each(p, |p| p.mouse_move(p.mouse.0, p.mouse.1));
    p.update_drag();
    p.field_mouse_move();
    p.with_vm(|cx| {
        let id = hover(cx);
        pointer(cx, id, "mouseMove", None, true);
    });
}
pub(crate) fn mouse_down(p: &mut Player) {
    super::legacy::each(p, Player::mouse_down);
    p.with_vm(|cx| {
        let id = hover(cx);
        pl(cx).pressed = Some(id);
        button(pl(cx), id, 2);
        let field = pl(cx).field(id).is_some_and(|t| t.selectable || t.input);
        set_focus(cx, field.then_some(id));
        if field {
            pl(cx).field_mouse_down();
        }
        pointer(cx, id, "mouseDown", None, true);
    });
}
pub(crate) fn mouse_up(p: &mut Player) {
    super::legacy::each(p, Player::mouse_up);
    p.field_mouse_up();
    p.with_vm(|cx| {
        let id = hover(cx);
        let pressed = pl(cx).pressed.take();
        button(pl(cx), id, 1);
        pointer(cx, id, "mouseUp", None, true);
        if pressed == Some(id) {
            pointer(cx, id, "click", None, true);
            let now = cx.host.now_ms();
            let double = st(cx)
                .input
                .last_click
                .replace((id, now))
                .is_some_and(|(i, t)| i == id && now - t < 500.);
            if double && pl(cx).a3(id).is_some_and(|a| a.double) {
                st(cx).input.last_click = None;
                pointer(cx, id, "doubleClick", None, true);
            }
        } else if let Some(old) = pressed {
            button(pl(cx), old, 0);
            pointer(cx, old, "releaseOutside", None, true);
        }
    });
}

pub fn set_focus(cx: &mut Cx, to: Option<NodeId>) {
    let old = pl(cx).focused_field().or(st(cx).focus);
    if old == to {
        return;
    }
    let field = to.filter(|&i| pl(cx).field(i).is_some());
    pl(cx).focus = field;
    st(cx).focus = to.filter(|_| field.is_none());
    for (target, other, ty) in [(old, to, "focusOut"), (to, old, "focusIn")] {
        if let Some(o) = target.and_then(|i| pl(cx).obj(i)) {
            let related = other.and_then(|i| pl(cx).obj(i));
            events::fire(
                cx,
                &Value::Obj(o),
                "FocusEvent",
                ty,
                &[true.into(), false.into(), related.into()],
            );
        }
    }
}

pub(crate) fn key(p: &mut Player, code: u8, ch: u32, down: bool) {
    super::legacy::each(p, |p| if down { p.key_down(code, ch) } else { p.key_up(code, ch) });
    p.with_vm(|cx| {
        let s = st(cx);
        let focus = s.focus.unwrap_or(s.stage);
        let p = pl(cx);
        let id = p.focused_field().unwrap_or(focus);
        if let Some(o) = p.obj(id) {
            let args = [
                true.into(),
                false.into(),
                Value::Uint(ch),
                Value::Uint(code as u32),
                0.into(),
                p.keys[17].into(),
                p.keys[18].into(),
                p.keys[16].into(),
            ];
            events::fire(
                cx,
                &Value::Obj(o),
                "KeyboardEvent",
                if down { "keyDown" } else { "keyUp" },
                &args,
            );
        }
    });
    if down {
        p.field_key_down(code, ch);
        field_events(p);
    }
}
pub(crate) fn field_events(p: &mut Player) {
    let queue = std::mem::take(&mut p.script_events);
    p.with_vm(|cx| {
        for event in queue {
            if let ScriptEvent::Method {
                node, name: "onChanged", ..
            } = event
            {
                if let Some(o) = pl(cx).obj(node) {
                    events::fire(cx, &Value::Obj(o), "Event", "change", &[true.into()]);
                }
            }
        }
    });
}
pub(crate) fn cursor(p: &Player, s: &State) -> &'static str {
    if s.input.hidden {
        return "none";
    }
    match s.input.cursor.as_str() {
        "button" | "hand" => return "pointer",
        "ibeam" => return "text",
        "arrow" => return "default",
        _ => {}
    }
    for id in chain(p, p.hover) {
        if p.a3(id).is_some_and(|a| {
            !a.no_hand && (a.button_mode || matches!(p.tree.get(id).map(|n| n.kind), Some(NodeKind::Button(_))))
        }) {
            return "pointer";
        }
    }
    if p.over_field() { "text" } else { "default" }
}

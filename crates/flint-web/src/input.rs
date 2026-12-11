//! DOM input: pointer events on the canvas become stage-pixel mouse
//! moves, presses and releases; keyboard events (while the canvas has
//! focus, or nothing else does) become Flash key codes.

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::{Inner, handle_requests};

/// A DOM listener kept so it can be removed.
pub struct Listener {
    target: web_sys::EventTarget,
    name: &'static str,
    f: Closure<dyn FnMut(web_sys::Event)>,
}

impl Listener {
    pub fn remove(self) {
        let _ = self.target.remove_event_listener_with_callback(self.name, self.f.as_ref().unchecked_ref());
    }
}

fn listen(target: &web_sys::EventTarget, name: &'static str, f: impl FnMut(web_sys::Event) + 'static) -> Listener {
    let f = Closure::<dyn FnMut(web_sys::Event)>::new(f);
    let _ = target.add_event_listener_with_callback(name, f.as_ref().unchecked_ref());
    Listener { target: target.clone(), name, f }
}

/// Runs `f` on the player, then the requests it made, with no borrow held
/// while events dispatch.
fn with(inner: &std::rc::Weak<RefCell<Inner>>, f: impl FnOnce(&mut Inner)) {
    let Some(inner) = inner.upgrade() else {
        return;
    };
    let (reqs, canvas) = {
        let Ok(mut i) = inner.try_borrow_mut() else {
            return;
        };
        if i.destroyed || i.sheet {
            return;
        }
        f(&mut i);
        (i.requests(), i.canvas.clone())
    };
    handle_requests(&inner, &canvas, reqs);
}

fn stage_xy(i: &mut Inner, e: &web_sys::MouseEvent) -> (f32, f32) {
    let r = i.canvas.get_bounding_client_rect();
    let x = (e.client_x() as f64 - r.left()) as f32 * i.dpr;
    let y = (e.client_y() as f64 - r.top()) as f32 * i.dpr;
    let vp = i.viewport();
    i.player.stage_point(&vp, x, y)
}

/// The character a key event types, or 0.
fn char_code(e: &web_sys::KeyboardEvent) -> u32 {
    let k = e.key();
    let mut chars = k.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => c as u32,
        _ => match k.as_str() {
            "Enter" => 13,
            "Backspace" => 8,
            "Tab" => 9,
            "Escape" => 27,
            "Delete" => 127,
            _ => 0,
        },
    }
}

/// DOM key codes are Flash's for the keys games use; a few differ.
fn flash_code(e: &web_sys::KeyboardEvent) -> u8 {
    let c = e.key_code();
    match c {
        // Firefox's codes for ; = -
        59 => 186,
        61 => 187,
        173 => 189,
        _ => c.min(255) as u8,
    }
}

/// Keys whose default action (scrolling, focus moves) the page must not
/// take while the movie has the keyboard.
fn swallow(code: u8) -> bool {
    matches!(code, 8 | 9 | 32 | 33 | 34 | 35 | 36 | 37 | 38 | 39 | 40)
}

pub fn attach(inner: &Rc<RefCell<Inner>>) {
    let canvas = inner.borrow().canvas.clone();
    let _ = canvas.set_attribute("tabindex", "0");
    let _ = canvas.style().set_property("outline", "none");
    let _ = canvas.style().set_property("touch-action", "none");
    let target: web_sys::EventTarget = canvas.clone().into();
    let Some(window) = web_sys::window() else {
        return;
    };
    let wtarget: web_sys::EventTarget = window.clone().into();
    let mut list = Vec::new();

    let w = Rc::downgrade(inner);
    list.push(listen(&target, "pointermove", move |e| {
        let Some(e) = e.dyn_ref::<web_sys::MouseEvent>() else {
            return;
        };
        with(&w, |i| {
            let (x, y) = stage_xy(i, e);
            i.player.mouse_move(x, y);
        });
    }));

    let w = Rc::downgrade(inner);
    let c2 = canvas.clone();
    list.push(listen(&target, "pointerdown", move |e| {
        let Some(me) = e.dyn_ref::<web_sys::MouseEvent>() else {
            return;
        };
        if me.button() != 0 {
            return;
        }
        let _ = c2.focus();
        if let Some(pe) = e.dyn_ref::<web_sys::PointerEvent>() {
            let _ = c2.set_pointer_capture(pe.pointer_id());
        }
        e.prevent_default();
        with(&w, |i| {
            let (x, y) = stage_xy(i, me);
            i.player.mouse_move(x, y);
            i.player.mouse_down();
        });
    }));

    let w = Rc::downgrade(inner);
    list.push(listen(&target, "pointerup", move |e| {
        let Some(me) = e.dyn_ref::<web_sys::MouseEvent>() else {
            return;
        };
        if me.button() != 0 {
            return;
        }
        with(&w, |i| {
            let (x, y) = stage_xy(i, me);
            i.player.mouse_move(x, y);
            i.player.mouse_up();
        });
    }));

    // Keys go to the movie when the canvas has focus or nothing does.
    let has_keys = {
        let c = canvas.clone();
        move || {
            let doc = web_sys::window().and_then(|w| w.document());
            match doc.and_then(|d| d.active_element()) {
                None => true,
                Some(a) => {
                    let ce: &web_sys::Element = c.as_ref();
                    a == *ce || a.tag_name().eq_ignore_ascii_case("body")
                }
            }
        }
    };

    let w = Rc::downgrade(inner);
    let hk = has_keys.clone();
    list.push(listen(&wtarget, "keydown", move |e| {
        let Some(ke) = e.dyn_ref::<web_sys::KeyboardEvent>() else {
            return;
        };
        if !hk() || ke.ctrl_key() || ke.meta_key() {
            return;
        }
        let code = flash_code(ke);
        if swallow(code) {
            e.prevent_default();
        }
        let ch = char_code(ke);
        with(&w, |i| i.player.key_down(code, ch));
    }));

    let w = Rc::downgrade(inner);
    list.push(listen(&wtarget, "keyup", move |e| {
        let Some(ke) = e.dyn_ref::<web_sys::KeyboardEvent>() else {
            return;
        };
        let code = flash_code(ke);
        if has_keys() && swallow(code) {
            e.prevent_default();
        }
        let ch = char_code(ke);
        with(&w, |i| i.player.key_up(code, ch));
    }));

    inner.borrow_mut().listeners = list;
}

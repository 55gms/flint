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

pub(crate) fn listen(target: &web_sys::EventTarget, name: &'static str, f: impl FnMut(web_sys::Event) + 'static) -> Listener {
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

/// A user gesture: the audio context may start.
fn gesture(inner: &std::rc::Weak<RefCell<Inner>>) {
    if let Some(i) = inner.upgrade() {
        if let Ok(i) = i.try_borrow() {
            if let Some(a) = &i.audio {
                a.resume();
            }
        }
    }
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
        gesture(&w);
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
        gesture(&w);
        with(&w, |i| {
            let (x, y) = stage_xy(i, me);
            i.player.mouse_move(x, y);
            i.player.mouse_up();
        });
        sync_text_focus(&w);
    }));

    // The hidden text area that holds the keyboard while an input text
    // field has focus, so mobile keyboards, IME and the clipboard work.
    let ta = make_textarea(&canvas);
    if let Some(ta) = &ta {
        inner.borrow_mut().textarea = Some(ta.clone());
    }

    // Keys go to the movie when the canvas (or its text area) has focus,
    // or nothing does.
    let has_keys = {
        let c = canvas.clone();
        let ta = ta.clone();
        move || {
            let doc = web_sys::window().and_then(|w| w.document());
            match doc.and_then(|d| d.active_element()) {
                None => true,
                Some(a) => {
                    let ce: &web_sys::Element = c.as_ref();
                    let on_ta = ta.as_ref().is_some_and(|t| {
                        let te: &web_sys::Element = t.as_ref();
                        a == *te
                    });
                    a == *ce || on_ta || a.tag_name().eq_ignore_ascii_case("body")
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
        if !hk() {
            return;
        }
        gesture(&w);
        let code = flash_code(ke);
        // IME and virtual keyboards report their text through the text
        // area's input event instead.
        let composing = ke.is_composing() || ke.key_code() == 229 || ke.key() == "Unidentified" || ke.key() == "Process";
        let in_field = w.upgrade().and_then(|i| i.try_borrow().ok().map(|i| i.player.text_input_focused())).unwrap_or(false);
        let shortcut = ke.ctrl_key() || ke.meta_key();
        let ch = if composing {
            0
        } else if shortcut {
            // Ctrl+A selects the field; other shortcuts (copy, paste,
            // reload …) stay with the browser.
            if in_field && code == 65 { 'a' as u32 } else { 0 }
        } else {
            char_code(ke)
        };
        if swallow(code) || (in_field && !shortcut && !composing && ch != 0) || (in_field && shortcut && code == 65) {
            e.prevent_default();
        }
        with(&w, |i| i.player.key_down(code, ch));
        sync_text_focus(&w);
    }));

    if let Some(ta) = &ta {
        let tt: web_sys::EventTarget = ta.clone().into();
        let w = Rc::downgrade(inner);
        let t2 = ta.clone();
        list.push(listen(&tt, "input", move |e| {
            let composing = e.dyn_ref::<web_sys::InputEvent>().is_some_and(|ie| ie.is_composing());
            if composing {
                return;
            }
            let v = t2.value();
            t2.set_value("");
            if !v.is_empty() {
                with(&w, |i| i.player.paste_text(&v));
            }
        }));
        let w = Rc::downgrade(inner);
        let t2 = ta.clone();
        list.push(listen(&tt, "compositionend", move |_| {
            let v = t2.value();
            t2.set_value("");
            if !v.is_empty() {
                with(&w, |i| i.player.paste_text(&v));
            }
        }));
        let w = Rc::downgrade(inner);
        list.push(listen(&tt, "paste", move |e| {
            let Some(ce) = e.dyn_ref::<web_sys::ClipboardEvent>() else {
                return;
            };
            e.prevent_default();
            let text = ce.clipboard_data().and_then(|d| d.get_data("text").ok()).unwrap_or_default();
            if !text.is_empty() {
                with(&w, |i| i.player.paste_text(&text));
            }
        }));
        for (name, cut) in [("copy", false), ("cut", true)] {
            let w = Rc::downgrade(inner);
            list.push(listen(&tt, name, move |e| {
                let Some(ce) = e.dyn_ref::<web_sys::ClipboardEvent>() else {
                    return;
                };
                let mut text = None;
                with(&w, |i| text = if cut { i.player.cut_selection() } else { i.player.selected_text() });
                if let (Some(t), Some(d)) = (text, ce.clipboard_data()) {
                    let _ = d.set_data("text/plain", &t);
                    e.prevent_default();
                }
            }));
        }
    }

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

    // Touch: pointer events already map touches to the mouse; a touch end
    // is also a gesture that may start audio.
    let w = Rc::downgrade(inner);
    list.push(listen(&target, "touchend", move |_| gesture(&w)));

    inner.borrow_mut().listeners = list;
}

/// An off-screen text area for text entry.
fn make_textarea(canvas: &web_sys::HtmlCanvasElement) -> Option<web_sys::HtmlTextAreaElement> {
    let doc = web_sys::window()?.document()?;
    let ta: web_sys::HtmlTextAreaElement = doc.create_element("textarea").ok()?.dyn_into().ok()?;
    let st = ta.style();
    for (k, v) in [
        ("position", "fixed"),
        ("left", "0"),
        ("top", "0"),
        ("width", "1px"),
        ("height", "1px"),
        ("opacity", "0"),
        ("pointer-events", "none"),
        ("resize", "none"),
        ("border", "0"),
        ("padding", "0"),
        ("font-size", "16px"),
    ] {
        let _ = st.set_property(k, v);
    }
    let _ = ta.set_attribute("aria-hidden", "true");
    let _ = ta.set_attribute("autocomplete", "off");
    let _ = ta.set_attribute("autocapitalize", "off");
    let _ = ta.set_attribute("spellcheck", "false");
    let _ = ta.set_attribute("tabindex", "-1");
    let parent = canvas.parent_node().or_else(|| doc.body().map(Into::into))?;
    parent.append_child(&ta).ok()?;
    Some(ta)
}

/// Moves the page's keyboard focus between the canvas and the text area
/// as an input text field gains or loses focus in the movie.
pub fn sync_text_focus(inner: &std::rc::Weak<RefCell<Inner>>) {
    let Some(inner) = inner.upgrade() else {
        return;
    };
    let Ok(i) = inner.try_borrow() else {
        return;
    };
    let Some(ta) = i.textarea.clone() else {
        return;
    };
    let want = i.player.text_input_focused();
    let canvas = i.canvas.clone();
    drop(i);
    let doc = web_sys::window().and_then(|w| w.document());
    let active = doc.and_then(|d| d.active_element());
    let te: &web_sys::Element = ta.as_ref();
    let ce: &web_sys::Element = canvas.as_ref();
    let on_ta = active.as_ref().is_some_and(|a| a == te);
    let on_canvas = active.as_ref().is_some_and(|a| a == ce);
    if want && !on_ta && (on_canvas || active.is_none()) {
        let _ = ta.focus();
    } else if !want && on_ta {
        let _ = canvas.focus();
    }
}

pub fn remove_textarea(ta: &web_sys::HtmlTextAreaElement) {
    ta.remove();
}

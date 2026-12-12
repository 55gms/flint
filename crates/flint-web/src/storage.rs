//! SharedObject storage in `localStorage`, under the same keys and in the
//! same encoding as Ruffle's web player (base64 of the `.sol` bytes), so
//! saves made under Ruffle load and `save-agent.js` sees the same keys.

use std::cell::RefCell;
use std::rc::Rc;

use flint_core::storage::{MemoryStorage, Storage};

use crate::Inner;
use crate::input::{Listener, listen};

/// `localStorage`, or memory when the page can't use it (sandboxed
/// frames, storage disabled).
pub enum WebStorage {
    Local(web_sys::Storage),
    Memory(MemoryStorage),
}

impl WebStorage {
    pub fn new() -> WebStorage {
        match web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            Some(s) => WebStorage::Local(s),
            None => WebStorage::Memory(MemoryStorage::default()),
        }
    }
}

impl Storage for WebStorage {
    fn get(&self, key: &str) -> Option<String> {
        match self {
            WebStorage::Local(s) => s.get_item(key).ok().flatten(),
            WebStorage::Memory(m) => m.get(key),
        }
    }

    fn set(&mut self, key: &str, value: &str) -> bool {
        match self {
            WebStorage::Local(s) => s.set_item(key, value).is_ok(),
            WebStorage::Memory(m) => m.set(key, value),
        }
    }

    fn remove(&mut self, key: &str) {
        match self {
            WebStorage::Local(s) => {
                let _ = s.remove_item(key);
            }
            WebStorage::Memory(m) => m.remove(key),
        }
    }
}

/// Writes every SharedObject when the page is hidden or left, as Ruffle
/// does, so progress isn't lost to a closed tab.
pub fn attach_flush(inner: &Rc<RefCell<Inner>>) -> Vec<Listener> {
    let Some(window) = web_sys::window() else {
        return Vec::new();
    };
    let flush = |weak: std::rc::Weak<RefCell<Inner>>| {
        move |_e: web_sys::Event| {
            if let Some(i) = weak.upgrade() {
                if let Ok(mut i) = i.try_borrow_mut() {
                    if !i.destroyed {
                        i.player.flush_shared_objects();
                    }
                }
            }
        }
    };
    let mut out = vec![listen(&window.clone().into(), "pagehide", flush(Rc::downgrade(inner)))];
    if let Some(doc) = window.document() {
        let weak = Rc::downgrade(inner);
        let d2 = doc.clone();
        let f = flush(weak);
        out.push(listen(&doc.into(), "visibilitychange", move |e| {
            if d2.hidden() {
                f(e);
            }
        }));
    }
    out
}

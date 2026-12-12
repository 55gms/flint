//! Where SharedObjects live between visits. The page backs it with
//! `localStorage`; values are strings (Ruffle's web format: base64 of the
//! `.sol` bytes).

use std::collections::HashMap;

pub trait Storage {
    fn get(&self, key: &str) -> Option<String>;
    /// False when the value could not be stored (quota, private mode).
    fn set(&mut self, key: &str, value: &str) -> bool;
    fn remove(&mut self, key: &str);
}

/// Storage that lasts as long as the player (tools, tests of the page
/// without localStorage).
#[derive(Default)]
pub struct MemoryStorage(pub HashMap<String, String>);

impl Storage for MemoryStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }

    fn set(&mut self, key: &str, value: &str) -> bool {
        self.0.insert(key.to_string(), value.to_string());
        true
    }

    fn remove(&mut self, key: &str) {
        self.0.remove(key);
    }
}

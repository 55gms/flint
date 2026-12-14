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

/// Ruffle-compatible localStorage key for a SharedObject.
#[cfg(feature = "avm1")]
pub fn shared_object_key(movie_url: &str, name: &str, local_path: Option<&str>) -> Option<String> {
    flint_avm1::builtins::shared_object::shared_object_key(movie_url, name, local_path, false)
}

#[cfg(feature = "avm1")]
pub fn base64_encode(bytes: &[u8]) -> String {
    flint_avm1::builtins::shared_object::base64_encode(bytes)
}

#[cfg(feature = "avm1")]
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    flint_avm1::builtins::shared_object::base64_decode(s)
}

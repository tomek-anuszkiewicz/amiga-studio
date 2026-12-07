use eframe::Storage;
use std::collections::HashMap;

/// In-memory implementation of eframe::Storage for headless deterministic testing
pub(super) struct MemoryStorage {
    data: HashMap<String, String>,
}

impl MemoryStorage {
    pub(super) fn new() -> Self {
        Self {
            data: HashMap::new(),
        }
    }
}

impl Storage for MemoryStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.data.get(key).cloned()
    }

    fn set_string(&mut self, key: &str, value: String) {
        self.data.insert(key.to_string(), value);
    }

    fn remove_string(&mut self, key: &str) {
        self.data.remove(key);
    }

    fn flush(&mut self) {}
}

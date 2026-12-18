//! Install the authored Library for the native application test window.

use super::EmulatorApp;
use std::path::PathBuf;

impl EmulatorApp {
    #[doc(hidden)]
    pub fn open_e2e_library(&mut self, root: PathBuf) -> Result<(), String> {
        let (catalog, source) = crate::library_catalog::open(&root, &self.player.catalog.selected)?;
        if source.is_none() {
            return Err("The E2E Library requires its authored configuration".into());
        }
        self.commit_library_root(root, catalog, source);
        Ok(())
    }
}

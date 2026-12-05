//! Installation, import and removal of Kickstarts in the active catalog.

use super::Entry;
use crate::EmulatorApp;

impl EmulatorApp {
    pub(crate) fn kickstart_can_be_deleted(&self, reference: &str) -> Result<(), String> {
        #[cfg(not(target_arch = "wasm32"))]
        let (catalog, matches) = {
            let root = self
                .player
                .desktop
                .library_root
                .as_deref()
                .ok_or("Choose a library")?;
            let path = super::native::managed_path(root, reference)?;
            let (catalog, _) = crate::library_catalog::read(root, &self.player.catalog.selected)?;
            (catalog, move |candidate: &str| {
                super::native::references(root, candidate, &path)
            })
        };
        #[cfg(target_arch = "wasm32")]
        let (catalog, matches) = (&self.player.catalog, |candidate: &str| {
            candidate == reference
        });
        let users: Vec<_> = catalog
            .configurations
            .iter()
            .filter(|configuration| matches(&configuration.launch.rom))
            .map(|configuration| configuration.name.as_str())
            .collect();
        if !users.is_empty() {
            return Err(format!("Kickstart is used by saved configurations: {}. Change their Kickstart choices and save first.", users.join(", ")));
        }
        if self.player.editor.as_ref().is_some_and(|editor| {
            editor
                .catalog
                .configurations
                .iter()
                .any(|configuration| matches(&configuration.launch.rom))
        }) {
            return Err("A configuration draft uses this Kickstart. Change its choice or discard the draft first.".into());
        }
        Ok(())
    }

    pub(crate) fn delete_catalog_kickstart(&mut self, reference: &str) -> Result<(), String> {
        self.kickstart_can_be_deleted(reference)?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let root = self
                .player
                .desktop
                .library_root
                .as_deref()
                .ok_or("Choose a library")?;
            let entries = super::native::delete(root, reference)?;
            self.kickstarts_changed(entries);
        }
        #[cfg(target_arch = "wasm32")]
        self.player
            .kickstarts
            .retain(|entry| entry.reference != reference);
        if self
            .player
            .manual_kickstart
            .as_deref()
            .is_some_and(|selected| super::same_reference(selected, reference))
        {
            self.player.manual_kickstart = None;
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn refresh_kickstarts(&mut self) {
        let loaded = self
            .player
            .desktop
            .library_root
            .as_deref()
            .map_or_else(|| Ok(Vec::new()), super::native::entries);
        self.install_kickstarts(loaded);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn install_kickstarts(&mut self, loaded: Result<Vec<Entry>, String>) {
        match loaded {
            Ok(entries) => {
                self.player.kickstarts = entries;
                self.player.desktop.kickstart_error = None;
            }
            Err(error) => {
                self.player.kickstarts.clear();
                self.player.desktop.kickstart_error = Some(error);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn kickstarts_changed(&mut self, entries: Vec<Entry>) {
        if let Some(sync) = &mut self.player.desktop.library_sync {
            sync.changed_locally();
        }
        self.install_kickstarts(Ok(entries));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn import_kickstart_file(&mut self, path: &std::path::Path) -> Result<(), String> {
        if !self.player.library_available()
            || self.player.editor.as_ref().is_some_and(|editor| {
                editor.desktop.library_root != self.player.desktop.library_root
            })
        {
            return Err("Open a library in Configurations before adding a Kickstart".into());
        }
        let root = self
            .player
            .desktop
            .library_root
            .as_deref()
            .ok_or("Choose a library")?;
        let entries = super::native::import(root, path)?;
        self.kickstarts_changed(entries);
        self.remember_kickstart_import(path);
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn supply_browser_kickstart(
        &mut self,
        name: String,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        let entry = Entry::browser(name, bytes)?;
        if !self
            .player
            .kickstarts
            .iter()
            .any(|existing| existing.reference == entry.reference)
        {
            self.player.kickstarts.push(entry);
        }
        Ok(())
    }
}

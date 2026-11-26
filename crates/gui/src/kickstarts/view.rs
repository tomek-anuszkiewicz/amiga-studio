//! Kickstart choices and removal in the player frontend.

use super::Entry;
use crate::player::PlayerScreen;
use crate::EmulatorApp;

const DELETE_DESCRIPTION: &str =
    "Saved state files may still need these exact Kickstart bytes from another source.";

fn choice(entries: &[Entry], position: usize) -> String {
    let entry = &entries[position];
    #[cfg(not(target_arch = "wasm32"))]
    if entry.release.is_some() {
        return format!("{} ({})", entry.name(), entry.filename);
    }
    if entries
        .iter()
        .filter(|other| other.name() == entry.name())
        .count()
        > 1
    {
        return format!("{} ({})", entry.name(), position + 1);
    }
    entry.name().to_owned()
}

fn describe(ui: &mut egui::Ui, entry: &Entry) {
    let status = ui.label(entry.status());
    if let Some(release) = entry.release {
        status.on_hover_text(format!(
            "Part {} · SHA-1 {} · CRC32 {}",
            release.part, release.sha1, release.crc32
        ));
    }
    ui.label(entry.support());
}

pub fn selector(ui: &mut egui::Ui, reference: &mut String, entries: &[Entry]) {
    let position = entries
        .iter()
        .position(|entry| entry.matches_reference(reference));
    let selected = position
        .map(|position| choice(entries, position))
        .unwrap_or_else(|| {
            if reference.is_empty() {
                return "Choose Kickstart".into();
            }
            #[cfg(target_arch = "wasm32")]
            {
                let name = reference
                    .split_once('/')
                    .map_or(reference.as_str(), |(_, name)| name);
                format!("Unavailable: {name}")
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                format!("Unregistered: {reference}")
            }
        });
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Kickstart");
        egui::ComboBox::from_id_salt("kickstart")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.selectable_value(reference, String::new(), "None");
                for (position, entry) in entries.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(
                            reference,
                            entry.reference.clone(),
                            choice(entries, position),
                        );
                        describe(ui, entry);
                    });
                }
            })
            .response
            .labelled_by(label.id);
        if let Some(entry) = position.map(|position| &entries[position]) {
            describe(ui, entry);
        } else if entries.is_empty() && (cfg!(target_arch = "wasm32") || reference.is_empty()) {
            ui.label("Add a Kickstart in Configurations.");
        }
    });
}

impl EmulatorApp {
    pub(crate) fn render_kickstart_actions(&mut self, ui: &mut egui::Ui) {
        if self.player.screen != PlayerScreen::Configuration {
            return;
        }
        let editable = self.player.editor.as_ref().is_some_and(|editor| {
            #[cfg(not(target_arch = "wasm32"))]
            if editor.library_root != self.player.library_root || !self.player.library_available() {
                return false;
            }
            !editor.saving
        });
        if ui
            .add_enabled(editable, egui::Button::new("Add Kickstart"))
            .clicked()
        {
            self.open_file_dialog(crate::file_actions::FileAction::AddKickstart);
        }
        if ui
            .add_enabled(
                editable && !self.player.kickstarts.is_empty(),
                egui::Button::new("Manage Kickstarts"),
            )
            .clicked()
        {
            self.player.manage_kickstarts = true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if ui
            .button("Supply Kickstart for restore")
            .on_hover_text(
                "Select an external Kickstart to use when importing or opening a saved state.",
            )
            .clicked()
        {
            self.open_file_dialog(crate::file_actions::FileAction::RestoreKickstart);
        }
    }

    pub(crate) fn render_kickstart_dialogs(&mut self, ctx: &egui::Context) {
        if self.player.screen != PlayerScreen::Configuration {
            return;
        }
        if let Some(reference) = self.player.delete_kickstart.clone() {
            let Some(entry) = self
                .player
                .kickstarts
                .iter()
                .find(|entry| entry.reference == reference)
            else {
                self.player.delete_kickstart = None;
                return;
            };
            let mut confirm = false;
            let mut cancel = false;
            let dialog = egui::Modal::new(egui::Id::unique("delete-kickstart")).show(ctx, |ui| {
                ui.set_max_width((ctx.viewport_rect().width() - 40.0).min(420.0));
                ui.heading("Delete Kickstart?");
                #[cfg(not(target_arch = "wasm32"))]
                ui.label(format!(
                    "Delete the managed copy of {} from this library?",
                    entry.filename
                ));
                #[cfg(target_arch = "wasm32")]
                ui.label(format!("Remove {} from this page?", entry.filename));
                ui.label(DELETE_DESCRIPTION);
                ui.horizontal(|ui| {
                    confirm = ui.button("Confirm deletion").clicked();
                    cancel = ui.button("Cancel deletion").clicked();
                });
            });
            if confirm {
                self.player.delete_kickstart = None;
                if let Err(error) = self.delete_catalog_kickstart(&reference) {
                    self.configuration_error(error);
                }
            } else if cancel || dialog.should_close() {
                self.player.delete_kickstart = None;
            }
            return;
        }
        if !self.player.manage_kickstarts {
            return;
        }
        let mut remove = None;
        let dialog = egui::Modal::new(egui::Id::unique("manage-kickstarts")).show(ctx, |ui| {
            ui.set_max_width((ctx.viewport_rect().width() - 40.0).min(550.0));
            ui.heading("Kickstarts");
            if let Some(error) = self
                .player
                .editor
                .as_ref()
                .and_then(|editor| editor.error.as_deref())
            {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            egui::ScrollArea::vertical()
                .max_height(ctx.viewport_rect().height() * 0.6)
                .show(ui, |ui| {
                    for (position, entry) in self.player.kickstarts.iter().enumerate() {
                        ui.push_id(&entry.reference, |ui| {
                            ui.strong(choice(&self.player.kickstarts, position));
                            ui.horizontal_wrapped(|ui| describe(ui, entry));
                            if ui.button("Delete Kickstart").clicked() {
                                remove = Some(entry.reference.clone());
                            }
                            ui.separator();
                        });
                    }
                });
            if ui.button("Done").clicked() {
                self.player.manage_kickstarts = false;
            }
        });
        if dialog.should_close() {
            self.player.manage_kickstarts = false;
        }
        if let Some(reference) = remove {
            match self.kickstart_can_be_deleted(&reference) {
                Ok(()) => {
                    if let Some(editor) = &mut self.player.editor {
                        editor.error = None;
                    }
                    self.player.delete_kickstart = Some(reference);
                }
                Err(error) => self.configuration_error(error),
            }
        }
    }

    fn kickstart_can_be_deleted(&self, reference: &str) -> Result<(), String> {
        #[cfg(not(target_arch = "wasm32"))]
        let (catalog, matches) = {
            let root = self
                .player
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

    fn delete_catalog_kickstart(&mut self, reference: &str) -> Result<(), String> {
        self.kickstart_can_be_deleted(reference)?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let root = self
                .player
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
                self.player.kickstart_error = None;
            }
            Err(error) => {
                self.player.kickstarts.clear();
                self.player.kickstart_error = Some(error);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn kickstarts_changed(&mut self, entries: Vec<Entry>) {
        if let Some(sync) = &mut self.player.library_sync {
            sync.changed_locally();
        }
        self.install_kickstarts(Ok(entries));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn import_kickstart_file(&mut self, path: &std::path::Path) -> Result<(), String> {
        if !self.player.library_available()
            || self
                .player
                .editor
                .as_ref()
                .is_some_and(|editor| editor.library_root != self.player.library_root)
        {
            return Err("Open a library in Configurations before adding a Kickstart".into());
        }
        let root = self
            .player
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

//! Kickstart choices and removal in the player frontend.

use crate::kickstarts::Entry;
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

pub(in crate::layout::session_manager) fn selector(
    ui: &mut egui::Ui,
    reference: &mut String,
    entries: &[Entry],
) {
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
    pub(in crate::layout::session_manager) fn render_kickstart_actions(
        &mut self,
        ui: &mut egui::Ui,
    ) {
        if self.player.screen != PlayerScreen::Configuration {
            return;
        }
        let editable = self.player.editor.as_ref().is_some_and(|editor| {
            #[cfg(not(target_arch = "wasm32"))]
            if editor.desktop.library_root != self.player.desktop.library_root
                || !self.player.library_available()
            {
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

    pub(in crate::layout::session_manager) fn render_kickstart_dialogs(
        &mut self,
        ctx: &egui::Context,
    ) {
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
}

//! Native Add game / Edit game form, separate from machine configuration.

use super::image_preview::{draw_image_preview, preview};
use crate::library_edit::{validate_game_name, GameDraft};
use crate::EmulatorApp;
use exchange::machine_config::FLOPPY_DRIVE_COUNT;
use std::borrow::Cow;

impl EmulatorApp {
    pub(super) fn render_library_editor(&mut self, ui: &mut egui::Ui, writable: bool) {
        let Some(mut draft) = self.player.native.library_editor.take() else {
            return;
        };
        ui.heading(if draft.original.is_some() {
            "Edit game"
        } else {
            "Add game"
        });
        let name_id = ui.make_persistent_id("game_name");
        let description_id = ui.make_persistent_id("game_description");
        let locked_game = draft
            .original
            .as_ref()
            .filter(|game| self.player.native.save_catalog.has_pending_deletion(game));
        let rename_allowed = locked_game.is_none();
        let label = ui.label("Game name");
        let response = ui.add_enabled(
            rename_allowed,
            egui::TextEdit::singleline(&mut draft.name)
                .id(name_id)
                .hint_text("Game name")
                .desired_width(400.0),
        );
        response
            .labelled_by(label.id)
            .on_hover_text("The game name also determines its directory inside the library");
        let folder = locked_game.map_or_else(
            || {
                self.player
                    .native
                    .library_root
                    .as_deref()
                    .unwrap_or_else(|| std::path::Path::new(""))
                    .join(&draft.name)
            },
            |game| game.directory.clone(),
        );
        ui.label(format!("Folder: {}", folder.display()));
        if rename_allowed {
            ui.small("The name is also the folder name. Renaming keeps existing saves and disk assignments.");
        } else {
            ui.small("Undo pending save deletions or wait for them before renaming this game.");
        }
        if !draft.name.is_empty() {
            if let Err(error) = validate_game_name(&draft.name) {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        }
        let valid_name = validate_game_name(&draft.name).is_ok()
            && locked_game.is_none_or(|game| draft.name == game.manifest.title);
        ui.add_space(8.0);
        let label = ui.label("Description (optional)");
        let response = ui.add(
            egui::TextEdit::multiline(&mut draft.description)
                .id(description_id)
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        response
            .labelled_by(label.id)
            .on_hover_text("Optional notes shown when selecting this game in the library");
        let selected = self
            .player
            .catalog
            .configurations
            .iter()
            .find(|c| c.id == draft.configuration)
            .map_or("Select configuration", |c| c.name.as_str());
        egui::ComboBox::from_label("Configuration")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for configuration in &self.player.catalog.configurations {
                    ui.selectable_value(
                        &mut draft.configuration,
                        configuration.id.clone(),
                        &configuration.name,
                    );
                }
            });
        ui.separator();
        render_artwork(ui, &mut draft, [name_id, description_id]);
        ui.separator();
        ui.strong("Disks");
        for (disk, allow_writing) in draft.existing_disks_mut() {
            ui.push_id(&disk.id, |ui| {
                ui.label(&disk.filename);
                write_preference(ui, allow_writing);
            });
        }
        let mut remove = None;
        for disk in draft.imports_mut() {
            ui.push_id(disk.key(), |ui| {
                ui.label(format!("To copy: {}", disk.filename()))
                    .on_hover_text(disk.source());
                write_preference(ui, &mut disk.allow_writing);
                if ui
                    .button("Remove from draft")
                    .on_hover_text(
                        "Do not copy this selected disk; its source file stays untouched",
                    )
                    .clicked()
                {
                    remove = Some(disk.key());
                }
            });
        }
        if let Some(key) = remove {
            draft.remove_import(key);
        }
        if ui.button("Add disks...").on_hover_text("Select ADF, ZIP or 7z files. The app copies the chosen ADFs when you save the game.").clicked() {
            if let Some(paths) = self.pick_library_disks() {
                let issues = draft.add_disks(&paths);
                self.file_error = (!issues.is_empty()).then(|| issues.join("\n"));
            }
        }
        let connected = self
            .player
            .catalog
            .configurations
            .iter()
            .find(|configuration| configuration.id == draft.configuration)
            .map(|configuration| configuration.launch.drives);
        ui.separator();
        ui.strong("Startup disks");
        for drive in 0..FLOPPY_DRIVE_COUNT {
            ui.horizontal(|ui| {
                let label = ui.label(format!("DF{drive}"));
                let selected = draft.startup_disk(drive);
                let selected_label = selected.as_ref().map_or("Empty", |disk| {
                    draft
                        .startup_choices()
                        .find_map(|(choice, name)| (choice == *disk).then_some(name))
                        .unwrap_or("Unavailable disk")
                });
                let mut change = None;
                egui::ComboBox::from_id_salt(("startup_disk", drive))
                    .selected_text(selected_label)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(selected.is_none(), "Empty").clicked() {
                            change = Some(None);
                        }
                        for (disk, name) in draft.startup_choices() {
                            if ui
                                .selectable_label(selected.as_ref() == Some(&disk), name)
                                .clicked()
                            {
                                change = Some(Some(disk));
                            }
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text("Choose the disk to insert on normal boot or player Reset");
                if let Some(choice) = change {
                    draft.select_startup_disk(drive, choice);
                }
                if connected.is_some_and(|drives| !drives[drive]) {
                    ui.weak("Disconnected");
                }
            });
        }
        if let Some(error) = &self.file_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.separator();
        let mut save = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            save = ui
                .add_enabled(
                    writable && connected.is_some() && valid_name && !self.player.busy,
                    egui::Button::new("Save game"),
                )
                .on_hover_text(
                    "Create or update this game's files; selected disk sources are preserved",
                )
                .clicked();
            cancel = ui
                .button("Cancel")
                .on_hover_text("Discard this draft without changing game files")
                .clicked();
        });
        if cancel {
            self.file_error = None;
            return;
        }
        if let Some((connected, sync)) = connected
            .zip(self.player.native.library_sync.as_ref())
            .filter(|_| save)
        {
            let edits_active = self
                .player
                .native
                .active_game
                .as_ref()
                .zip(draft.original.as_ref())
                .is_some_and(|(active, original)| active.same_entry(original));
            let rename_blocker = if edits_active && rename_allowed && draft.directory_would_move() {
                self.game_disks_blocking_rename()
            } else {
                None
            };
            let result = if let Some(disks) = rename_blocker {
                let instruction = if cfg!(windows) {
                    "Eject these mounted disks before renaming this game."
                } else {
                    "Set writable drives to Read only or eject their disks before renaming this game."
                };
                Err(format!("{instruction} {disks}"))
            } else if rename_allowed {
                draft.save(&sync.root, connected)
            } else {
                draft.save_with_rename_allowed(&sync.root, connected, false)
            };
            match result {
                Ok(saved) => {
                    if let Some(original) = &draft.original {
                        self.relocate_start_state_deletions(original, &saved.game);
                    }
                    self.complete_library_edit(saved.game, edits_active, ui.ctx());
                    self.file_error =
                        (!saved.import_issues.is_empty()).then(|| saved.import_issues.join("\n"));
                    return;
                }
                Err(error) => self.file_error = Some(error),
            }
        }
        self.player.native.library_editor = Some(draft);
    }

    fn game_disks_blocking_rename(&self) -> Option<String> {
        let disks: Vec<_> = self
            .host
            .status
            .drives
            .iter()
            .enumerate()
            .filter(|(_, drive)| {
                drive.write_access || (cfg!(windows) && drive.inserted && drive.write_source)
            })
            .map(|(index, _)| {
                let name = self.player.mounted[index]
                    .as_ref()
                    .and_then(|id| self.player.disks.iter().find(|disk| &disk.id == id))
                    .map(|disk| disk.label.as_str());
                match name {
                    Some(name) => format!("DF{index} ({name})"),
                    None => format!("DF{index}"),
                }
            })
            .collect();
        (!disks.is_empty()).then(|| disks.join(", "))
    }
}

fn render_artwork(ui: &mut egui::Ui, draft: &mut GameDraft, text_fields: [egui::Id; 2]) {
    ui.strong("Cover image (optional)");
    let paste_hint = if cfg!(target_os = "macos") {
        "Paste an image with Command+V."
    } else {
        "Paste an image with Ctrl+V."
    };
    ui.horizontal_wrapped(|ui| {
        if ui
            .button("Choose image...")
            .on_hover_text(
                "Select a JPEG or PNG to preview and store with this game when you save.",
            )
            .clicked()
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JPEG and PNG images", &["jpg", "jpeg", "png"])
                .pick_file()
            {
                draft.artwork_error = draft.choose_artwork(&path).err();
            }
        }
        ui.label(paste_hint);
    });

    let paste = crate::window_keyboard::with_artwork_paste(ui.ctx(), |paste| paste.pending.take());
    if let Some(paste) = paste {
        let text_paste = ui
            .memory(|memory| memory.focused().is_some_and(|id| text_fields.contains(&id)))
            && ui.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Paste(_)))
            });
        if !text_paste {
            draft.artwork_error = paste.and_then(|image| draft.set_artwork(image)).err();
        }
    }

    let preview = if let Some(artwork) = &draft.artwork {
        draw_image_preview(ui, "draft_cover", artwork.revision, 160.0, || {
            Some(Cow::Borrowed(&artwork.image))
        })
    } else {
        draft
            .original
            .as_ref()
            .and_then(|game| game.artwork.as_deref())
            .is_some_and(|bytes| preview(ui, "draft_cover", bytes, 160.0))
    };
    if !preview {
        ui.weak("No cover image");
    }
    if let Some(error) = &draft.artwork_error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    ui.small("With no declared image, the library checks cover.jpg, cover.jpeg and cover.png in that order. The library picks up file changes automatically.");
}

fn write_preference(ui: &mut egui::Ui, allow_writing: &mut bool) {
    ui.checkbox(allow_writing, "Allow writing on insertion")
        .on_hover_text("Request write access when this disk is inserted. Read only can be changed for the current mount in Game.");
}

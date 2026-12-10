//! Browse the single supplied game and explicitly choose a start or saved session.

use crate::EmulatorApp;

impl EmulatorApp {
    pub(super) fn render_library(&mut self, ui: &mut egui::Ui) {
        let Some(game) = self.player.packaged_game() else {
            return;
        };
        ui.heading(&game.title);
        if let Some(artwork) = &game.artwork {
            image(
                ui,
                egui::Id::unique(("package-art", &game.id)),
                || artwork.clone(),
                240.0,
            );
        }
        if !game.description.is_empty() {
            ui.label(&game.description);
        }
        let mut reset = false;
        let mut prepared = None;
        let mut preview_request = None;
        let mut load = None;
        let mut delete = None;
        let mut preview = self.player.browser.preview.clone();
        let enabled = !self.player.busy && !self.player.browser.overlap;
        ui.add_enabled_ui(enabled, |ui| {
            reset = ui
                .button("Reset")
                .on_hover_text("Start the game with its configured startup disks.")
                .clicked();
            for start in &game.start_states {
                let source = format!("start:{}", start.id);
                ui.push_id(&source, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(&start.name);
                        if ui
                            .button("Preview")
                            .on_hover_text(
                                "View the full saved picture without loading the machine.",
                            )
                            .clicked()
                        {
                            preview = Some(source.clone());
                        }
                        if ui
                            .button("Load")
                            .on_hover_text("Restore this progress and open Game.")
                            .clicked()
                        {
                            prepared = Some(start.id.clone());
                        }
                    });
                    if preview.as_deref() == Some(&source) {
                        match self.player.browser.start_previews.get(&start.id) {
                            Some(Some(Ok(bytes))) => image(
                                ui,
                                egui::Id::unique(("starting-preview", &start.id)),
                                || bytes.clone(),
                                ui.available_width(),
                            ),
                            Some(Some(Err(error))) => {
                                ui.label(error);
                            }
                            Some(None) => {
                                ui.label("Reading preview…");
                            }
                            None => preview_request = Some((start.id.clone(), start.bytes.clone())),
                        }
                    }
                });
            }
            for row in &self.player.browser.rows {
                ui.push_id(&row.slot, |ui| {
                    let title = match row.slot.as_str() {
                        "quick" => "Quick save",
                        "auto" => "Autosave",
                        _ => "Save",
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(title);
                        if ui
                            .button("Preview")
                            .on_hover_text(
                                "View the full saved picture without loading the machine.",
                            )
                            .clicked()
                        {
                            preview = Some(row.slot.clone());
                        }
                        if ui
                            .button("Load")
                            .on_hover_text("Restore this progress and open Game.")
                            .clicked()
                        {
                            load = Some(row.slot.clone());
                        }
                        if row.slot.starts_with("save-")
                            && ui
                                .button("Delete")
                                .on_hover_text("Remove this ordinary save from the browser.")
                                .clicked()
                        {
                            delete = Some(row.slot.clone());
                        }
                        ui.label(&row.timestamp);
                    });
                    if preview.as_deref() == Some(&row.slot) {
                        image(
                            ui,
                            egui::Id::unique((&row.slot, &row.preview)),
                            || {
                                web_sys::window()
                                    .and_then(|window| window.atob(&row.preview).ok())
                                    .map_or_else(Vec::new, |text| {
                                        text.chars().map(|value| value as u8).collect()
                                    })
                            },
                            ui.available_width(),
                        );
                    }
                });
            }
        });
        let saved = prepared
            .and_then(|id| game.start_states.iter().find(|state| state.id == id))
            .map(|state| String::from_utf8(state.bytes.clone()));
        self.player.browser.preview = preview;
        if let Some((id, document)) = preview_request {
            self.request_start_preview(id, document);
        }
        if let Some(saved) = saved {
            match saved {
                Ok(json) => self.start_packaged_game(Some(json)),
                Err(error) => self.file_error = Some(error.to_string()),
            }
        } else if let Some(slot) = load {
            self.load_package_progress(&slot);
        } else if let Some(slot) = delete {
            self.delete_package_progress(&slot);
        } else if reset {
            if self.player.active_configuration.is_some() {
                self.reset_player();
            } else {
                self.start_packaged_game(None);
            }
        }
    }
}

fn image(ui: &mut egui::Ui, id: egui::Id, bytes: impl FnOnce() -> Vec<u8>, max_width: f32) {
    let texture = ui
        .data_mut(|data| data.get_temp::<egui::TextureHandle>(id))
        .or_else(|| {
            let image = image::load_from_memory(&bytes()).ok()?.into_rgba8();
            let pixels = egui::ColorImage::from_rgba_unmultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            );
            let texture =
                ui.ctx()
                    .load_texture(format!("{id:?}"), pixels, egui::TextureOptions::LINEAR);
            ui.data_mut(|data| data.insert_temp(id, texture.clone()));
            Some(texture)
        });
    if let Some(texture) = texture {
        ui.add(egui::Image::new(&texture).max_width(max_width));
    }
}

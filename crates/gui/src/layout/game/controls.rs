//! Wide and compact Game controls, drive actions and offline instructions.

#[cfg(not(target_arch = "wasm32"))]
use crate::game_library::{LibraryGame, PlayerSave};
use crate::host_commands::{DriveStatus, HostCommand};
use crate::keyboard_input::KeyCommand;
use crate::layout::disk_selector::{disk_dropdown, DRIVE_LABELS, READ_ONLY_LABEL};
use crate::player::PlayerScreen;
use crate::EmulatorApp;

const PLAYER_GUIDE: &str = include_str!("../../../../../docs/player/README.md");
const SIDE_PANEL_MIN_WINDOW_WIDTH: f32 = 850.0;
const SIDE_PANEL_DEFAULT_WIDTH: f32 = 220.0;
const SIDE_PANEL_MIN_WIDTH: f32 = 192.0;
const SIDE_PANEL_MAX_WIDTH: f32 = 460.0;

impl EmulatorApp {
    pub(super) fn render_player_controls(&mut self, ui: &mut egui::Ui) {
        let available_width = ui.available_width();
        if available_width >= SIDE_PANEL_MIN_WINDOW_WIDTH {
            // eframe persists this Panel's size in egui memory, alongside other UI preferences.
            egui::Panel::right("game_controls")
                .default_size(SIDE_PANEL_DEFAULT_WIDTH)
                .size_range(SIDE_PANEL_MIN_WIDTH..=SIDE_PANEL_MAX_WIDTH.min(available_width * 0.45))
                .resizable(true)
                .show(ui, |ui| {
                    let bounds = ui.available_rect_before_wrap();
                    ui.set_min_width(bounds.width());
                    let mut controls = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
                    controls.shrink_clip_rect(bounds);
                    self.render_player_tabs(&mut controls);
                });
        } else {
            let max_content_height = ui.available_height() * 0.55;
            egui::Panel::bottom("compact_game_controls").show(ui, |ui| {
                egui::CollapsingHeader::new("Game controls").show(ui, |ui| {
                    // A bottom panel initially has only its collapsed height. Give
                    // the scroll area room to measure its body and grow the panel.
                    ui.set_max_height(max_content_height);
                    self.render_player_tabs(ui);
                });
            });
        }
    }

    fn render_player_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(!self.player.show_instructions, "Controls")
                .on_hover_text("Show disk and session controls.")
                .clicked()
            {
                self.player.show_instructions = false;
            }
            if ui
                .selectable_label(self.player.show_instructions, "Instructions")
                .on_hover_text("Read the built-in player guide while keeping this session open.")
                .clicked()
            {
                self.player.show_instructions = true;
            }
        });
        ui.separator();
        let tab = if self.player.show_instructions {
            "instructions"
        } else {
            "controls"
        };
        egui::ScrollArea::vertical()
            .id_salt(tab)
            .max_height(ui.available_height())
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if self.player.show_instructions {
                    if ui.button("Open Configurations")
                        .on_hover_text("Pause the session and open the editor for the actual keyboard and controller bindings.")
                        .clicked()
                    {
                        self.navigate_player(PlayerScreen::Configuration);
                    }
                    render_player_guide(ui);
                } else {
                    self.player_controls(ui);
                }
            });
    }

    fn player_controls(&mut self, ui: &mut egui::Ui) {
        let label_width = ui
            .painter()
            .layout_no_wrap(
                "DF0:".into(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x;
        let row_height = ui.spacing().interact_size.y;
        let activity_width = ui.text_style_height(&egui::TextStyle::Body);
        let selector_indent = label_width + activity_width + 2.0 * ui.spacing().item_spacing.x;
        for (drive, label) in DRIVE_LABELS.into_iter().enumerate() {
            let status = self.host.status.drives[drive];
            let drive_label = ui
                .horizontal(|ui| {
                    let drive_label =
                        ui.add_sized([label_width, row_height], egui::Label::new(label));
                    if status.connected {
                        let mut selected = self.player.mounted[drive].clone();
                        self.player.drive_activity[drive].show(
                            ui,
                            drive,
                            self.host.status.drive_reset_sequence,
                            status,
                            crate::layout::game::tokens(self.game_appearance.theme),
                        );
                        ui.add_enabled_ui(!self.player.busy, |ui| {
                            let width = ui.available_width();
                            disk_dropdown(
                                ui,
                                ("game_drive", drive),
                                &mut selected,
                                &self.player.disks,
                                width,
                                if status.inserted {
                                    "Snapshot media"
                                } else {
                                    "Empty"
                                },
                            )
                            .labelled_by(drive_label.id);
                        });
                        if selected != self.player.mounted[drive] {
                            self.mount_player_disk(drive, selected);
                        }
                    } else {
                        ui.allocate_space(egui::vec2(activity_width, row_height));
                        ui.label("Disconnected").on_hover_text(
                            "This drive is disabled in the active hardware configuration.",
                        );
                    }
                    drive_label.id
                })
                .inner;
            ui.horizontal(|ui| {
                ui.add_space(selector_indent);
                let mut read_only = status.read_only;
                let reason = self.disk_protection_reason(drive, status);
                if ui
                    .add_enabled(
                        reason.is_none(),
                        egui::Checkbox::new(&mut read_only, READ_ONLY_LABEL),
                    )
                    .labelled_by(drive_label)
                    .on_hover_text(reason.unwrap_or("Protect the disk from guest writes."))
                    .on_disabled_hover_text(reason.unwrap_or_default())
                    .changed()
                {
                    self.queue_player_disk_control(HostCommand::SetDiskReadOnly {
                        drive,
                        read_only,
                    });
                }
            });
            if status.write_failed {
                self.render_disk_write_failure(ui, drive);
            }
        }
        ui.separator();
        let execution_label = if self.host.status.running {
            "Pause"
        } else {
            "Resume"
        };
        if self
            .shortcut_tooltip(
                ui.add_enabled(
                    !self.player.busy && !self.host.pause_requested() && self.host.can_edit(),
                    egui::Button::new(execution_label),
                ),
                KeyCommand::Pause,
                self.execution_help(),
            )
            .on_disabled_hover_text("Wait for the current operation to finish.")
            .clicked()
        {
            self.apply_key_command(KeyCommand::Pause, ui.ctx());
        }
        #[cfg(not(target_arch = "wasm32"))]
        let library_game = self.player.active_game.is_some();
        #[cfg(target_arch = "wasm32")]
        let library_game = false;
        let reset_help = if library_game {
            "Restore this game's startup disks, then reset and run with the current hardware and ROM."
        } else {
            "Reset and run the current machine with the disks already inserted."
        };
        if ui
            .add_enabled(!self.player.busy, egui::Button::new("Reset"))
            .on_hover_text(reset_help)
            .clicked()
        {
            self.reset_player();
        }
        ui.horizontal_wrapped(|ui| {
            if library_game {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.spacing_mut().button_padding.x = 4.0;
            }
            if self
                .shortcut_tooltip(
                    ui.add_enabled(!self.player.busy, egui::Button::new("Quick save")),
                    KeyCommand::QuickSave,
                    "Capture progress as the current quicksave.",
                )
                .on_disabled_hover_text("Wait for the current operation to finish.")
                .clicked()
            {
                self.apply_key_command(KeyCommand::QuickSave, ui.ctx());
            }
            if self
                .shortcut_tooltip(
                    ui.add_enabled(self.quick_load_available(), egui::Button::new("Quick load")),
                    KeyCommand::QuickLoad,
                    "Restore the quicksave and resume play.",
                )
                .on_disabled_hover_text("A usable quicksave is required.")
                .clicked()
            {
                self.apply_key_command(KeyCommand::QuickLoad, ui.ctx());
            }
            #[cfg(not(target_arch = "wasm32"))]
            if library_game {
                self.render_capture_buttons(ui);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if self
                .shortcut_tooltip(
                    ui.add_enabled(!self.player.busy, egui::Button::new("Export state…")),
                    KeyCommand::SaveState,
                    "Export the current machine to a snapshot file.",
                )
                .clicked()
            {
                self.apply_key_command(KeyCommand::SaveState, ui.ctx());
            }
            if self
                .shortcut_tooltip(
                    ui.add_enabled(!self.player.busy, egui::Button::new("Import state…")),
                    KeyCommand::LoadState,
                    "Restore a machine from a snapshot file.",
                )
                .clicked()
            {
                self.apply_key_command(KeyCommand::LoadState, ui.ctx());
            }
        });
        for (drive, label) in DRIVE_LABELS.into_iter().enumerate() {
            let status = self.host.status.drives[drive];
            if !status.connected || !status.inserted || status.write_failed {
                continue;
            }
            let reason = if status.write_conflict {
                Some("This ADF is also mounted in another drive.")
            } else {
                (!status.write_access).then(|| self.disk_write_access_reason(drive))
            };
            if let Some(reason) = reason {
                ui.horizontal_top(|ui| {
                    ui.label(label);
                    ui.add(egui::Label::new(reason).wrap());
                });
            }
        }
        ui.separator();
        #[cfg(not(target_arch = "wasm32"))]
        if ui
            .button("Library")
            .on_hover_text("Pause this session and browse the library.")
            .clicked()
        {
            self.navigate_player(PlayerScreen::Library);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(game) = self.player.active_game.clone() {
            self.render_session_saves(ui, &game);
        }
    }

    fn disk_protection_reason(&self, drive: usize, status: DriveStatus) -> Option<&'static str> {
        if !status.connected {
            return Some("This drive is disconnected.");
        }
        if !status.inserted {
            return Some("This drive is empty.");
        }
        if status.write_failed {
            return Some("Retry or discard the failed disk write first.");
        }
        if self.player.busy {
            return Some("Wait for the current operation to finish.");
        }
        (status.read_only && !status.write_access).then(|| self.disk_write_access_reason(drive))
    }

    fn disk_write_access_reason(&self, drive: usize) -> &'static str {
        let has_file = self.player.mounted[drive].as_ref().is_some_and(|id| {
            self.player
                .disks
                .iter()
                .any(|disk| &disk.id == id && disk.file.is_some())
        });
        #[cfg(target_arch = "wasm32")]
        if has_file {
            return "The browser has not granted write permission for this ADF.";
        }
        #[cfg(not(target_arch = "wasm32"))]
        if has_file {
            return "Write access to this ADF is unavailable.";
        }
        "This disk has no writable ADF file."
    }

    fn render_disk_write_failure(&mut self, ui: &mut egui::Ui, drive: usize) {
        if let Some(error) = self
            .host
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.disk_write_error(drive))
        {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.push_id(("disk-write-failure", drive), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!self.player.busy, egui::Button::new("Retry write"))
                    .clicked()
                {
                    self.queue_player_disk_control(HostCommand::RetryDiskWrite { drive });
                }
                if ui
                    .add_enabled(!self.player.busy, egui::Button::new("Discard write"))
                    .on_hover_text("Keep the last valid ADF and discard the failed recording.")
                    .clicked()
                {
                    self.queue_player_disk_control(HostCommand::DiscardDiskWrite { drive });
                }
            });
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn render_capture_buttons(&mut self, ui: &mut egui::Ui) {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let text_width = ["Screenshot", "Cover"]
            .into_iter()
            .map(|label| {
                ui.painter()
                    .layout_no_wrap(label.into(), font.clone(), ui.visuals().text_color())
                    .size()
                    .x
                    .ceil()
            })
            .sum::<f32>();
        let width = text_width + 4.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x;
        ui.allocate_ui_with_layout(
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                if ui
                    .push_id("amiga-game-screenshot-button", |ui| {
                        ui.button("Screenshot")
                            .on_hover_text(
                                "Save the displayed Amiga image to this game's Screenshots folder.",
                            )
                            .clicked()
                    })
                    .inner
                {
                    self.take_game_screenshot();
                }
                if ui
                    .push_id("amiga-game-cover-button", |ui| {
                        ui.button("Cover")
                            .on_hover_text(
                                "Use the displayed Amiga image as the active game's library cover.",
                            )
                            .clicked()
                    })
                    .inner
                {
                    self.capture_library_cover();
                }
            },
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn render_session_saves(&mut self, ui: &mut egui::Ui, game: &LibraryGame) {
        ui.separator();
        ui.heading("Saved progress");
        if let Some(latest) = self
            .player
            .saves
            .iter()
            .filter_map(PlayerSave::timestamp)
            .max()
        {
            ui.label(format!(
                "Latest save: {}",
                self.player.save_catalog.times.label(latest)
            ));
        }
        let height = ui
            .available_height()
            .min(ui.viewport_rect().height() * 0.35);
        egui::ScrollArea::vertical()
            .id_salt("session-saves")
            .max_height(height.max(60.0))
            .auto_shrink([false, true])
            .show(ui, |ui| self.render_save_catalog(ui, game, true));
    }
}

fn render_player_guide(ui: &mut egui::Ui) {
    ui.set_max_width(ui.available_width().min(540.0));
    let mut paragraph = String::new();
    for line in PLAYER_GUIDE.lines().chain([""]) {
        if line.is_empty() || line.starts_with('#') {
            if !paragraph.is_empty() {
                ui.label(std::mem::take(&mut paragraph));
                ui.add_space(4.0);
            }
            if let Some(title) = line.strip_prefix("# ") {
                ui.heading(title);
            } else if let Some(title) = line.strip_prefix("## ") {
                ui.strong(title);
            }
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(line);
        }
    }
}

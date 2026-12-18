//! Launch the supplied game and store this origin's progress and input controls.

use super::{PlayerEffect, PlayerScreen, PlayerState, SessionDisk};
use crate::browser_package::PackagedGame;
use crate::host_commands::{
    GameStartup, HostCommand, HostValue, RestoreMedia, SaveSnapshot, StorageFailure, StorageOutcome,
};
use crate::player_config::{ConfigurationCatalog, ControlConfiguration, JoystickMapping};
use crate::runtime::HostEffect;
use crate::EmulatorApp;
use exchange::host_runtime::{
    package_overlapping, package_save, package_task, poll_package_task, register_package,
};
use exchange::machine_config::MachineConfig;
use exchange::media::{DiskSource, MachineSetup, SourceImage, StartupDisk};
use exchange::save_metadata::{SaveAssociation, SaveDocumentReply, SaveDocumentRequest};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy)]
pub struct View;
pub const GAME: View = View;

#[derive(Debug, Deserialize)]
pub struct ProgressRow {
    pub slot: String,
    pub timestamp: String,
    pub preview: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Preferences {
    controls: ControlConfiguration,
    mappings: Vec<JoystickMapping>,
}

#[derive(Debug, Deserialize)]
struct StorageError {
    cause: String,
    quota: bool,
}

#[derive(Debug, Default, Deserialize)]
struct DatabaseReply {
    entries: Option<Vec<ProgressRow>>,
    document: Option<String>,
    bases: Option<BTreeMap<String, String>>,
    preferences: Option<String>,
    error: Option<StorageError>,
}

#[derive(Debug, Default)]
pub struct PackagedPlayer {
    game: Option<PackagedGame>,
    disk_sources: Vec<DiskSource>,
    task: Option<(u32, &'static str, String)>,
    pub(crate) rows: Vec<ProgressRow>,
    pub(crate) preview: Option<String>,
    pub(crate) start_previews: HashMap<String, Option<Result<Vec<u8>, String>>>,
    pub(crate) overlap: bool,
    waiting_to_start: bool,
    pub(crate) autosaving: bool,
}

impl PlayerState {
    #[cfg(feature = "fps-benchmark")]
    pub(crate) fn package_autosave_pending(&self) -> bool {
        self.browser.autosaving
    }
    pub(crate) fn packaged_game(&self) -> Option<&PackagedGame> {
        self.browser.game.as_ref()
    }
    pub(crate) fn is_active_library(&self) -> bool {
        true
    }
}

impl EmulatorApp {
    pub(crate) fn initialize_package(&mut self) -> Result<(), String> {
        let game = crate::browser_package::embedded_game()?;
        register_package(&game.id);
        self.player.browser.disk_sources = game
            .disks
            .iter()
            .enumerate()
            .map(|(index, disk)| {
                crate::disk_storage::register_packaged_disk(
                    index as u32 + 1,
                    &disk.id,
                    &disk.filename,
                    &disk.bytes,
                )
            })
            .collect();
        self.player.catalog = ConfigurationCatalog {
            configurations: vec![game.configuration.clone()],
            selected: game.configuration.id.clone(),
            mappings: game.mappings.clone(),
            ..Default::default()
        };
        self.player.autosave.reset();
        self.player.browser.game = Some(game);
        self.start_database_task("open", "", "");
        Ok(())
    }

    fn start_database_task(&mut self, action: &'static str, slot: &str, argument: &str) {
        self.player.busy = true;
        self.player.browser.task =
            Some((package_task(action, slot, argument), action, slot.into()));
    }

    pub(crate) fn poll_browser_player(&mut self, ctx: &egui::Context) {
        self.player.browser.overlap = package_overlapping();
        if self.player.browser.overlap {
            self.player.captured = false;
        }
        if let Some((id, _, _)) = &self.player.browser.task {
            if let Some(result) = poll_package_task(*id) {
                let Some((_, action, slot)) = self.player.browser.task.take() else {
                    return;
                };
                self.player.busy = false;
                match serde_json::from_str::<DatabaseReply>(&result) {
                    Ok(reply) => self.finish_database_task(action, &slot, reply),
                    Err(error) => self.file_error = Some(format!("Invalid local catalog: {error}")),
                }
            }
        }
        if self.player.browser.waiting_to_start && !self.player.browser.overlap {
            self.player.browser.waiting_to_start = false;
            self.start_packaged_game(None);
        }
        let running = self.player.screen == PlayerScreen::Session
            && self.host.status.running
            && self.player.active_configuration.is_some()
            && !self.player.browser.overlap;
        if self.player.autosave.tick(ctx.input(|i| i.time), running) && !self.player.busy {
            self.player.autosave.started();
            self.save_package_progress("auto");
        }
    }

    fn finish_database_task(&mut self, action: &str, slot: &str, reply: DatabaseReply) {
        if action == "save" {
            self.player.browser.autosaving = false;
        }
        if let Some(error) = reply.error {
            if matches!(action, "load" | "open") && !error.quota {
                self.file_error = Some(error.cause);
            } else {
                if action == "preferences" {
                    if let Some(editor) = &mut self.player.editor {
                        editor.saving = false;
                    }
                }
                self.record_storage_failure(StorageFailure {
                    operation: match (action, slot) {
                        ("save", "quick") => "Quick Save",
                        ("save", "auto") => "Autosave",
                        ("save", _) => "Save progress",
                        ("preferences", _) => "Save input settings",
                        ("load", _) => "Load progress",
                        ("open", _) => "Open the saved progress catalog",
                        _ => "Delete saved progress",
                    }
                    .into(),
                    cause: error.cause,
                    space_exhausted: error.quota,
                    outcome: StorageOutcome::NotPublished,
                    medium: None,
                    drive: None,
                });
            }
            return;
        }
        if let Some(rows) = reply.entries {
            self.player.browser.rows = rows;
        }
        match action {
            "open" => {
                if let Some(settings) = reply.preferences {
                    if let Err(error) = self.load_package_preferences(&settings) {
                        self.file_error = Some(error);
                        return;
                    }
                }
                self.player.browser.waiting_to_start = self.player.browser.rows.is_empty()
                    && self
                        .player
                        .packaged_game()
                        .is_some_and(|game| game.start_states.is_empty());
            }
            "load" => {
                if let Some(document) = reply.document {
                    self.start_packaged_session(Some(document), reply.bases);
                }
            }
            "preferences" => {
                if let Some(editor) = &mut self.player.editor {
                    editor.saving = false;
                    editor.transaction.persisted = true;
                    self.save_configuration_edit();
                }
            }
            "save" if slot != "auto" => {
                self.toast_message = Some(("Progress saved".into(), super::TOAST_DURATION_FRAMES));
            }
            _ => {}
        }
    }

    fn load_package_preferences(&mut self, json: &str) -> Result<(), String> {
        let preferences: Preferences =
            serde_json::from_str(json).map_err(|error| error.to_string())?;
        let mut catalog = self.player.catalog.clone();
        let config = catalog
            .configurations
            .first_mut()
            .ok_or("Missing package configuration")?;
        if config.controls.ports.each_ref().map(|p| p.device)
            != preferences.controls.ports.each_ref().map(|p| p.device)
        {
            return Err("Saved controls belong to different ports".into());
        }
        config.controls = preferences.controls;
        catalog.mappings = preferences.mappings;
        catalog.validate_all()?;
        self.player.catalog = catalog;
        Ok(())
    }

    pub(crate) fn save_package_preferences(&mut self) -> Result<(), String> {
        let editor = self
            .player
            .editor
            .as_ref()
            .ok_or("Missing input settings")?;
        let config = editor
            .catalog
            .selected()
            .ok_or("Missing package configuration")?;
        let json = serde_json::to_string(&Preferences {
            controls: config.controls.clone(),
            mappings: editor.catalog.mappings.clone(),
        })
        .map_err(|error| error.to_string())?;
        self.start_database_task("preferences", "", &json);
        Ok(())
    }

    pub(crate) fn start_packaged_game(&mut self, document: Option<String>) {
        self.start_packaged_session(document, None);
    }

    fn start_packaged_session(
        &mut self,
        document: Option<String>,
        saved_bases: Option<BTreeMap<String, String>>,
    ) {
        if self.player.busy || self.player.browser.overlap {
            return;
        }
        let Some(game) = self.player.packaged_game() else {
            return;
        };
        let Some(configuration) = self.player.catalog.selected().cloned() else {
            return;
        };
        let disks: Vec<_> = game
            .disks
            .iter()
            .enumerate()
            .map(|(index, disk)| SessionDisk {
                id: disk.id.clone(),
                label: disk.filename.clone(),
                bytes: None,
                file: self.player.browser.disk_sources.get(index).copied(),
                read_only: !disk.allow_writing,
            })
            .collect();
        let association = SaveAssociation {
            game_id: Some(game.id.clone()),
            mounted: game.mounted.clone(),
        };
        let selected = game.mounted.each_ref().map(|id| {
            id.as_ref()
                .and_then(|id| disks.iter().find(|disk| &disk.id == id))
        });
        let ports = configuration.controls.ports.each_ref().map(|p| p.device);
        let command = if let Some(json) = document {
            if let Err(error) = self.host_sources_available(&configuration.controls) {
                self.file_error = Some(error);
                return;
            }
            HostCommand::RestorePlayer {
                json,
                game_id: association.game_id.clone(),
                ports,
                resume: !self.host.status.manually_paused,
                media: RestoreMedia {
                    roms: vec![SourceImage {
                        name: Some(configuration.launch.rom.clone()),
                        bytes: game.rom.clone(),
                    }],
                    saved_bases,
                    disk_files: disks
                        .iter()
                        .filter_map(|disk| Some((disk.id.clone(), disk.file?)))
                        .collect(),
                    ..Default::default()
                },
            }
        } else {
            HostCommand::Launch {
                setup: MachineSetup {
                    config: MachineConfig {
                        preset: configuration.launch.preset,
                        video: configuration.launch.video,
                    },
                    rom: game.rom.clone(),
                    drives: configuration.launch.drives,
                    ports,
                    disks: Default::default(),
                },
                association: association.clone(),
                rom_name: Some(configuration.launch.rom.clone()),
                disk_files: selected.map(|disk| disk.and_then(|disk| disk.file)),
                disk_names: selected.map(|disk| disk.map(|disk| disk.label.clone())),
                read_only: selected.map(|disk| disk.is_none_or(|disk| disk.read_only)),
            }
        };
        self.player.busy = true;
        self.host.queue_effect(
            command,
            HostEffect::Player(PlayerEffect::Launch {
                configuration,
                mappings: self.player.catalog.mappings.clone(),
                disks,
                association,
            }),
        );
    }

    pub(crate) fn save_package_progress(&mut self, slot: &'static str) {
        if self.player.busy || self.player.active_configuration.is_none() {
            return;
        }
        self.player.busy = true;
        self.player.browser.autosaving = slot == "auto";
        self.host.queue_effect(
            HostCommand::SaveSnapshot,
            HostEffect::Player(PlayerEffect::PackageSave(slot)),
        );
    }

    pub(super) fn store_package_save(&mut self, slot: &str, snapshot: &SaveSnapshot) {
        match package_save(slot, snapshot) {
            Ok(id) => {
                self.player.busy = true;
                self.player.browser.task = Some((id, "save", slot.into()));
            }
            Err(cause) => {
                self.player.browser.autosaving = false;
                self.record_storage_failure(StorageFailure::unpublished("Save progress", cause));
            }
        }
    }

    pub(crate) fn request_start_preview(&mut self, id: String, document: Vec<u8>) {
        self.player.browser.start_previews.insert(id.clone(), None);
        self.host.queue_effect(
            HostCommand::SaveDocument(SaveDocumentRequest::Inspect(document)),
            HostEffect::PackagePreview(id),
        );
    }

    pub(crate) fn complete_start_preview(&mut self, id: String, result: Result<HostValue, String>) {
        let result = result.and_then(|value| match value {
            HostValue::SaveDocument(SaveDocumentReply::Metadata(metadata)) => {
                Ok(metadata.screenshot_png)
            }
            _ => Err("The worker did not return a save preview".into()),
        });
        self.player.browser.start_previews.insert(id, Some(result));
    }

    pub(crate) fn load_package_progress(&mut self, slot: &str) {
        self.start_database_task("load", slot, "");
    }
    pub(crate) fn delete_package_progress(&mut self, slot: &str) {
        self.start_database_task("delete", slot, "");
    }

    pub(super) fn apply_player_view(&mut self, _mode: View) {}
    pub(super) fn prepare_configuration_screen(&mut self) {}
    pub(super) fn refresh_screen_kickstarts(&mut self, _screen: PlayerScreen) {}
    pub(super) fn finish_entering_player_screen(&mut self, _screen: PlayerScreen, _mode: View) {}
    pub(super) fn finish_player_launch(&mut self, _restored: bool) {}
    pub(crate) fn sync_session_title(&self, _ctx: &egui::Context) {
        if let Some(document) = web_sys::window().and_then(|window| window.document()) {
            document.set_title(crate::app::APPLICATION_TITLE);
        }
    }

    pub(super) fn library_startup_disks(&self) -> Result<Option<GameStartup>, String> {
        let Some(game) = self.player.packaged_game() else {
            return Ok(None);
        };
        let selected = game.mounted.each_ref().map(|id| {
            id.as_ref()
                .and_then(|id| self.player.disks.iter().find(|disk| &disk.id == id))
        });
        Ok(Some(GameStartup {
            game_id: game.id.clone(),
            disks: selected.map(|disk| {
                disk.map(|disk| StartupDisk {
                    id: disk.id.clone(),
                    name: Some(disk.label.clone()),
                    prepared: None,
                })
            }),
            disk_files: selected.map(|disk| disk.and_then(|disk| disk.file)),
            read_only: selected.map(|disk| disk.is_none_or(|disk| disk.read_only)),
        }))
    }
    pub(super) fn try_library_quicksave(&mut self) -> bool {
        self.save_package_progress("quick");
        true
    }
    pub(super) fn try_library_quick_load(&mut self) -> bool {
        if self.quick_load_available() {
            self.load_package_progress("quick");
        }
        true
    }
    pub(super) fn library_quicksave_available(&self) -> Option<bool> {
        Some(
            self.player
                .browser
                .rows
                .iter()
                .any(|entry| entry.slot == "quick"),
        )
    }
    pub(crate) fn editing_save_description(&self) -> bool {
        false
    }
}

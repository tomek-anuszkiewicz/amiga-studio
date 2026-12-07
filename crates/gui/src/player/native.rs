//! Native library state, media and view transitions for the player.

use super::{save_catalog, start_states, PlayerEffect, PlayerScreen, PlayerState, SessionDisk};
use crate::app_host::HostEffect;
use crate::game_library::{LibraryGame, ProgressWriteError, SaveKind};
use crate::host_commands::{GameStartup, HostCommand, HostValue, RestoreMedia, StorageFailure};
use crate::{EmulatorApp, ViewMode};

pub type View = ViewMode;
pub const GAME: View = ViewMode::ScreenOnly;

#[derive(Debug, Default)]
pub struct Player {
    pub restore_kickstart: Option<save_state::SourceImage>,
    pub(crate) kickstart_error: Option<String>,
    pub(crate) kickstart_adoption_error: Option<String>,
    pub(crate) active_library_root: Option<std::path::PathBuf>,
    pub library: crate::game_library::GameLibrary,
    pub(crate) library_sync: Option<crate::library_refresh::NativeLibrary>,
    pub library_root: Option<std::path::PathBuf>,
    pub(crate) library_error: Option<String>,
    pub(crate) migration_error: Option<String>,
    pub(crate) migrated_legacy: bool,
    pub(crate) catalog_source: Option<Vec<u8>>,
    pub(crate) missing_configuration: Option<MissingConfiguration>,
    pub library_editor: Option<crate::library_edit::GameDraft>,
    pub(crate) save_catalog: save_catalog::SaveCatalogActions,
    pub selected_game: Option<String>,
    pub(crate) library_filter: String,
    normalized_library_filter: String,
    pub selected_saves: Vec<crate::game_library::PlayerSave>,
    pub(crate) selected_save_error: Option<String>,
    pub(crate) unavailable_start_states: std::collections::HashMap<String, String>,
    pub(crate) start_state_name: Option<start_states::NameEdit>,
    pub(crate) start_state_deletions: Vec<start_states::PendingDeletion>,
    pub(super) start_state_deletion_clock: start_states::StartStateDeletionClock,
    pub active_game: Option<crate::game_library::LibraryGame>,
    pub saves: Vec<crate::game_library::PlayerSave>,
    pub(crate) session_save_error: Option<String>,
}

#[derive(Debug)]
pub struct LaunchTarget {
    pub(super) game: LibraryGame,
    pub(super) library_root: Option<std::path::PathBuf>,
}

#[derive(Debug)]
pub struct MissingConfiguration {
    pub game: crate::game_library::LibraryGame,
    pub save: Option<std::path::PathBuf>,
    pub start_state: Option<String>,
    pub replacement: String,
    pub error: Option<String>,
}

impl SessionDisk {
    pub(crate) fn from_library(
        disk: &crate::game_library::GameDisk,
        directory: &std::path::Path,
    ) -> Result<Self, String> {
        let path = disk.asset_path(directory)?;
        Ok(Self {
            id: disk.id.clone(),
            label: disk.filename.clone(),
            bytes: None,
            read_only: !disk.allow_writing,
            file: Some(crate::host_commands::DiskFile::Native(path)),
        })
    }
}

impl PlayerState {
    pub(crate) fn update_library_filter(&mut self) {
        self.native.normalized_library_filter = self.native.library_filter.to_lowercase();
    }
    pub(crate) fn normalized_library_filter(&self) -> &str {
        &self.native.normalized_library_filter
    }
    pub(crate) fn library_available(&self) -> bool {
        self.native.library_error.is_none()
            && self
                .native
                .library_root
                .as_ref()
                .is_some_and(|root| root.is_dir())
            && self
                .native
                .library_sync
                .as_ref()
                .is_none_or(|sync| sync.read_error.is_none())
    }

    pub(super) fn restore_media(&self) -> RestoreMedia {
        RestoreMedia {
            roms: self.native.restore_kickstart.iter().cloned().collect(),
            ..Default::default()
        }
    }

    pub(crate) fn is_active_library(&self) -> bool {
        self.native.active_library_root == self.native.library_root
    }
}

impl EmulatorApp {
    /// Requests a different view from the machine owner.
    pub fn set_view_mode(&mut self, mode: ViewMode) {
        if mode == ViewMode::Developer && self.player.screen != PlayerScreen::Session {
            if self.guard_configuration_navigation(PlayerScreen::Session) {
                if let Some(editor) = &mut self.player.editor {
                    editor.defer_entering_studio();
                }
                return;
            }
            self.enter_player_screen(PlayerScreen::Session, mode);
            return;
        }
        if self.view_mode == mode {
            return;
        }
        self.player.captured = false;
        self.view_mode = mode;
        self.host.switch_view(mode);
    }

    pub(super) fn apply_player_view(&mut self, mode: View) {
        self.set_view_mode(mode);
    }

    pub(super) fn prepare_configuration_screen(&mut self) {
        self.adopt_shared_kickstart();
    }

    pub(super) fn refresh_screen_kickstarts(&mut self, screen: PlayerScreen) {
        if screen == PlayerScreen::Configuration {
            self.refresh_kickstarts();
        }
    }

    pub(super) fn finish_entering_player_screen(&mut self, screen: PlayerScreen, mode: View) {
        if screen == PlayerScreen::Session {
            self.refresh_player_saves();
        }
        self.set_view_mode(mode);
    }

    pub(super) fn associate_player_launch(&mut self, target: LaunchTarget) {
        if !self
            .player
            .native
            .active_game
            .as_ref()
            .is_some_and(|active| {
                active.manifest.id == target.game.manifest.id
                    && self.player.native.active_library_root == target.library_root
            })
        {
            self.player.autosave.reset();
        }
        self.player.native.active_library_root = target.library_root;
        self.associate_library_game(target.game);
    }

    pub(super) fn finish_player_launch(&mut self) {
        let game_view = ViewMode::ScreenOnly;
        let resume_after_switch = self.view_mode != game_view || self.host.status.view != game_view;
        self.set_view_mode(game_view);
        if resume_after_switch && !self.host.status.manually_paused {
            // The launch requested playback. Run after the handoff's pause.
            self.host.queue(HostCommand::Run);
        }
        self.invalidate_inspection();
        self.refresh_player_saves();
    }

    pub(super) fn finish_library_progress(
        &mut self,
        game: LibraryGame,
        kind: SaveKind,
        value: HostValue,
    ) {
        if self.closing || self.host.storage_exhausted() {
            return;
        }
        if let HostValue::Snapshot(json) = value {
            let game = match game.resolve_current() {
                Ok(game) => game,
                Err(error) => {
                    self.record_storage_failure(StorageFailure::unpublished(
                        kind.operation(),
                        error,
                    ));
                    return;
                }
            };
            match crate::game_library::persist_progress(&game, &json, kind) {
                Ok(_) => {
                    if kind != SaveKind::Autosave {
                        self.toast_message =
                            Some(("Progress saved".into(), super::TOAST_DURATION_FRAMES));
                    }
                }
                Err(ProgressWriteError::Invalid(error)) => self.file_error = Some(error),
                Err(ProgressWriteError::Io(error)) => {
                    self.record_storage_failure(StorageFailure::from_io(kind.operation(), error));
                }
            }
            self.refresh_game_saves(&game.directory, &game.manifest.id);
        }
    }

    pub(crate) fn poll_native_autosave(&mut self, ctx: &egui::Context) {
        let eligible = self.player.native.active_game.is_some()
            && self.player.screen == PlayerScreen::Session
            && self.view_mode == ViewMode::ScreenOnly
            && self.host.status.view == ViewMode::ScreenOnly
            && !self.closing
            && !self.host.storage_exhausted()
            && self.host.status.gameplay_enabled()
            && !self.host.pause_requested();
        // Eframe supplies a host timestamp. A headless frame without one has
        // only egui's predicted animation time and cannot schedule progress.
        let Some(now) = ctx.input(|input| input.raw.time) else {
            return;
        };
        if self.player.autosave.tick(now, eligible) && eligible && !self.player.busy {
            self.player.autosave.started();
            self.save_library_progress(SaveKind::Autosave);
        }
    }

    pub(crate) fn sync_session_title(&self, ctx: &egui::Context) {
        let game_title = self
            .player
            .native
            .active_game
            .as_ref()
            .map(|game| game.manifest.title.as_str());
        let title = game_title.unwrap_or(crate::app::APPLICATION_TITLE);
        ctx.send_viewport_cmd_to(
            egui::ViewportId::ROOT,
            egui::ViewportCommand::Title(title.to_owned()),
        );
    }

    pub(super) fn library_session_disk(&self, id: &str) -> Result<Option<SessionDisk>, String> {
        if let Some(active) = &self.player.native.active_game {
            let game = active.resolve_current()?;
            let disk = game
                .manifest
                .disks
                .iter()
                .find(|disk| disk.id == id)
                .ok_or("This disk is missing from the game's manifest")?;
            return SessionDisk::from_library(disk, &game.directory).map(Some);
        }
        Ok(None)
    }

    pub(super) fn library_startup_disks(&self) -> Result<Option<GameStartup>, String> {
        self.player
            .native
            .active_game
            .as_ref()
            .map(|game| game.resolve_current().and_then(|game| game.startup_disks()))
            .transpose()
    }

    pub(crate) fn save_library_progress(&mut self, kind: SaveKind) {
        if self.player.busy || self.closing || self.host.storage_exhausted() {
            return;
        }
        let Some(game) = self.player.native.active_game.clone() else {
            return;
        };
        self.player.busy = true;
        self.host.queue_effect(
            HostCommand::SaveSnapshot,
            HostEffect::Player(PlayerEffect::LibraryProgress { game, kind }),
        );
    }

    pub(super) fn try_library_quicksave(&mut self) -> bool {
        if self.player.native.active_game.is_some() {
            self.save_library_progress(SaveKind::Quick);
            return true;
        }
        false
    }

    pub(super) fn try_library_quick_load(&mut self) -> bool {
        if let Some(game) = self.player.native.active_game.clone() {
            self.quick_load_library_save(game);
            return true;
        }
        false
    }

    pub(super) fn library_quicksave_available(&self) -> Option<bool> {
        self.player.native.active_game.as_ref().map(|game| {
            self.player.native.saves.iter().any(|save| {
                save.quicksave()
                    && save.header.is_some()
                    && self
                        .player
                        .native
                        .save_catalog
                        .deadline(game, &save.path)
                        .is_none()
            })
        })
    }

    pub(crate) fn editing_save_description(&self) -> bool {
        self.player.native.save_catalog.description.is_some()
    }
}

//! Desktop library state, media and view transitions for the player.

use super::{save_catalog, start_states, PlayerEffect, PlayerScreen, PlayerState, SessionDisk};
use crate::app_host::HostEffect;
use crate::game_library::LibraryGame;
use crate::host_commands::{GameStartup, HostCommand, HostValue, RestoreMedia};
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
    pub normal_boot: bool,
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
            file: Some(crate::host_commands::DiskFile::Native(path)),
        })
    }
}

impl PlayerState {
    pub(crate) fn update_library_filter(&mut self) {
        self.desktop.normalized_library_filter = self.desktop.library_filter.to_lowercase();
    }
    pub(crate) fn normalized_library_filter(&self) -> &str {
        &self.desktop.normalized_library_filter
    }
    pub(crate) fn library_available(&self) -> bool {
        self.desktop.library_error.is_none()
            && self
                .desktop
                .library_root
                .as_ref()
                .is_some_and(|root| root.is_dir())
            && self
                .desktop
                .library_sync
                .as_ref()
                .is_none_or(|sync| sync.read_error.is_none())
    }

    pub(super) fn restore_media(&self) -> RestoreMedia {
        RestoreMedia {
            roms: self.desktop.restore_kickstart.iter().cloned().collect(),
            ..Default::default()
        }
    }

    pub(crate) fn is_active_library(&self) -> bool {
        self.desktop.active_library_root == self.desktop.library_root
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
        self.player.desktop.active_library_root = target.library_root;
        self.associate_library_game(target.game);
    }

    pub(super) fn finish_player_launch(&mut self) {
        let game_view = ViewMode::ScreenOnly;
        let resume_after_switch = self.view_mode != game_view || self.host.status.view != game_view;
        self.set_view_mode(game_view);
        if resume_after_switch {
            // The launch requested playback. Run after the handoff's pause.
            self.host.queue(HostCommand::Run);
        }
        self.invalidate_inspection();
        let migration = self
            .player
            .desktop
            .active_game
            .as_ref()
            .and_then(|game| crate::game_library::initialize_quicksave(game).err());
        self.refresh_player_saves();
        if let Some(error) = migration {
            self.player.desktop.session_save_error = Some(error);
        }
    }

    pub(super) fn finish_library_quicksave(&mut self, game: LibraryGame, value: HostValue) {
        if let HostValue::Snapshot(json) = value {
            match crate::game_library::persist_quicksave(&game, &json) {
                Ok(_) => {
                    self.toast_message =
                        Some(("Progress saved".into(), super::TOAST_DURATION_FRAMES))
                }
                Err(error) => self.file_error = Some(error),
            }
            self.refresh_game_saves(&game.directory, &game.manifest.id);
        }
    }

    pub(crate) fn sync_session_title(&self, ctx: &egui::Context) {
        let game_title = self
            .player
            .desktop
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
        if let Some(active) = &self.player.desktop.active_game {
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
            .desktop
            .active_game
            .as_ref()
            .map(|game| game.resolve_current().and_then(|game| game.startup_disks()))
            .transpose()
    }

    pub(super) fn try_library_quicksave(&mut self) -> bool {
        if let Some(active) = &self.player.desktop.active_game {
            let game = match active.resolve_current() {
                Ok(game) => game,
                Err(error) => {
                    self.file_error = Some(error);
                    return true;
                }
            };
            self.player.busy = true;
            self.host.queue_effect(
                HostCommand::SaveSnapshot,
                HostEffect::Player(PlayerEffect::LibraryQuickSave { game }),
            );
            return true;
        }
        false
    }

    pub(super) fn try_library_quick_load(&mut self) -> bool {
        if let Some(game) = self.player.desktop.active_game.clone() {
            self.quick_load_library_save(game);
            return true;
        }
        false
    }

    pub(super) fn library_quicksave_available(&self) -> Option<bool> {
        self.player.desktop.active_game.as_ref().map(|game| {
            self.player.desktop.saves.iter().any(|save| {
                save.quicksave
                    && save.header.is_some()
                    && self
                        .player
                        .desktop
                        .save_catalog
                        .deadline(game, &save.path)
                        .is_none()
            })
        })
    }

    pub(crate) fn editing_save_description(&self) -> bool {
        self.player.desktop.save_catalog.description.is_some()
    }
}

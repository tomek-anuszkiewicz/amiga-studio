//! Desktop file dialogs, library state imports and snapshot export.

use super::{FileAction, FileCompletion, FileResult, FileSelection, TOAST_DURATION_FRAMES};
use crate::app_host::HostEffect;
use crate::disk_import::DISK_EXTENSIONS;
use crate::host_commands::{HostCommand, HostValue, RestoreMedia};
use crate::EmulatorApp;
use save_state::SaveAssociation;
use std::path::{Path, PathBuf};

#[path = "history.rs"]
mod history;
pub use history::FileHistory;
use history::STORAGE_KEY;

#[derive(Debug)]
pub enum HostFileCompletion {
    LibraryState {
        message: String,
        game: Box<crate::game_library::LibraryGame>,
        disks: Vec<crate::player::SessionDisk>,
    },
    Save(std::path::PathBuf),
}

#[derive(Debug, Clone, Copy)]
enum PendingDialog {
    Open(FileAction),
    Save,
}

pub(super) enum HostFileSelection {
    AddKickstart(PathBuf),
    RestoreKickstart(PathBuf),
}

type PickFile = dyn FnMut(rfd::FileDialog) -> Option<PathBuf> + Send + Sync;

pub struct FilePicker {
    history: FileHistory,
    pick_file: Box<PickFile>,
    pending: Option<PendingDialog>,
}

impl Default for FilePicker {
    fn default() -> Self {
        Self::with_callback(rfd::FileDialog::pick_file)
    }
}

impl std::fmt::Debug for FilePicker {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("FilePicker")
            .field("history", &self.history)
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

impl FilePicker {
    pub(crate) fn with_callback(
        pick_file: impl FnMut(rfd::FileDialog) -> Option<PathBuf> + Send + Sync + 'static,
    ) -> Self {
        Self {
            history: FileHistory::default(),
            pick_file: Box::new(pick_file),
            pending: None,
        }
    }

    pub(crate) fn restore_history(&mut self, storage: &dyn eframe::Storage) {
        self.history = eframe::get_value(storage, STORAGE_KEY).unwrap_or_default();
    }

    pub(crate) fn persist_history(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, &self.history);
    }

    pub(crate) fn is_open(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn open(app: &mut EmulatorApp, action: FileAction) -> FileResult {
        if !app.release_input_for_file_dialog() {
            app.file_picker.pending = Some(PendingDialog::Open(action));
            return Ok(None);
        }
        let picker = &mut app.file_picker;
        let dialog = match action {
            FileAction::SetupDisk(_) => picker.disk_dialog(action.title()),
            FileAction::AddKickstart | FileAction::RestoreKickstart => {
                let mut dialog = rfd::FileDialog::new()
                    .set_title(action.title())
                    .add_filter("Kickstart", action.extensions());
                if let Some(directory) = picker.history.rom_picker_directory() {
                    dialog = dialog.set_directory(directory);
                }
                dialog
            }
            FileAction::State => rfd::FileDialog::new()
                .set_title(action.title())
                .add_filter("Supported files", action.extensions()),
        };
        let Some(path) = (picker.pick_file)(dialog) else {
            return Ok(None);
        };
        match action {
            FileAction::State => read_state_file(&path).map(Some),
            FileAction::AddKickstart => Ok(Some(FileSelection::Host(
                HostFileSelection::AddKickstart(path),
            ))),
            FileAction::RestoreKickstart => Ok(Some(FileSelection::Host(
                HostFileSelection::RestoreKickstart(path),
            ))),
            FileAction::SetupDisk(drive) => Ok(Some(FileSelection::Disks {
                drive,
                selection: app.read_setup_disk(&path),
            })),
        }
    }

    pub(super) fn poll(app: &mut EmulatorApp, ctx: &egui::Context) -> FileResult {
        let result = match app.file_picker.pending.take() {
            Some(PendingDialog::Open(action)) => Self::open(app, action),
            Some(PendingDialog::Save) => {
                Self::save(app);
                Ok(None)
            }
            None => return Ok(None),
        };
        if app.file_picker.is_open() {
            ctx.request_repaint_after(crate::host_runtime::HOST_RETRY_DELAY);
        }
        result
    }

    pub(super) fn save(app: &mut EmulatorApp) {
        if !app.release_input_for_file_dialog() {
            app.file_picker.pending = Some(PendingDialog::Save);
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Save Amiga 500 State")
            .add_filter("Amiga Save State", &["json"])
            .set_file_name("amiga-state.json")
            .save_file()
        {
            app.save_state_file(&path);
        }
    }

    fn disk_dialog(&self, title: &str) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter("ADF or archive", DISK_EXTENSIONS);
        if let Some(directory) = self.history.disk_picker_directory() {
            dialog = dialog.set_directory(directory);
        }
        dialog
    }
}

impl EmulatorApp {
    pub(super) fn prepare_restore_media(
        &self,
        association: &SaveAssociation,
        message: String,
    ) -> Result<(RestoreMedia, FileCompletion), String> {
        let game = match (&self.player.desktop.active_game, &association.game_id) {
            (Some(active), Some(id)) if active.manifest.id == *id => {
                Some(active.resolve_current()?)
            }
            (Some(_), _) => return Err("Save belongs to another game".into()),
            (None, Some(id)) => {
                let game = self
                    .player
                    .desktop
                    .library
                    .games
                    .iter()
                    .find(|game| game.manifest.id == *id)
                    .ok_or("Open this save's game library in Configurations")?;
                Some(game.resolve_current()?)
            }
            (None, None) => None,
        };
        let mut media = if let Some(game) = &game {
            self.library_restore_media(game, association)?
        } else {
            self.player.manual_restore_media(true)
        };
        let root = game
            .as_ref()
            .and_then(|game| game.directory.parent())
            .or(self.player.desktop.active_library_root.as_deref())
            .or(self.player.desktop.library_root.as_deref());
        let configuration = game
            .as_ref()
            .and_then(|game| {
                self.player
                    .catalog
                    .configurations
                    .iter()
                    .find(|configuration| configuration.id == game.manifest.configuration)
            })
            .or_else(|| self.current_input_configuration());
        if let Some(root) = root {
            if let Some(rom) =
                configuration.and_then(|config| self.read_legacy_save_rom(root, config))
            {
                media.roms.push(rom);
            }
            crate::kickstarts::native::extend_restore_roms(root, &mut media.roms);
        }
        if let Some(opened) = self
            .player
            .desktop
            .library_root
            .as_deref()
            .filter(|opened| Some(*opened) != root)
        {
            crate::kickstarts::native::extend_restore_roms(opened, &mut media.roms);
        }
        let effect = if let Some(game) = game {
            let disks = game.session_disks()?;
            FileCompletion::Host(HostFileCompletion::LibraryState {
                message,
                game: Box::new(game),
                disks,
            })
        } else {
            FileCompletion::State(message)
        };
        Ok((media, effect))
    }

    pub(super) fn complete_host_file_action(
        &mut self,
        action: HostFileCompletion,
        value: Result<HostValue, String>,
        ctx: &egui::Context,
    ) {
        match action {
            HostFileCompletion::LibraryState {
                message,
                game,
                disks,
            } => {
                if self.player.active_configuration.is_none() {
                    self.player.activate_selected_configuration();
                }
                self.player.disks = disks;
                self.player.desktop.active_library_root =
                    game.directory.parent().map(std::path::Path::to_path_buf);
                self.associate_library_game(Some(*game));
                self.refresh_player_saves();
                self.state_loaded(message);
                self.sync_session_title(ctx);
            }
            HostFileCompletion::Save(path) => {
                if let Ok(HostValue::Snapshot(json)) = value {
                    match std::fs::write(&path, json) {
                        Ok(()) => {
                            self.toast_message = Some((
                                format!("State saved to {}", path.display()),
                                TOAST_DURATION_FRAMES,
                            ))
                        }
                        Err(error) => {
                            self.file_error = Some(format!("Could not save state: {error}"))
                        }
                    }
                }
            }
        }
    }

    pub(super) fn clear_restored_inspection(&mut self) {
        self.invalidate_inspection();
        self.studio.disassembly_view_addr = None;
    }

    fn release_input_for_file_dialog(&mut self) -> bool {
        self.player.captured = false;
        self.host.keyboard_pending.clear();
        self.host
            .runtime
            .as_ref()
            .is_none_or(|runtime| runtime.input_sender().set_enabled(false, false, false))
    }

    pub(super) fn accept_host_file_selection(&mut self, selection: HostFileSelection) {
        match selection {
            HostFileSelection::AddKickstart(path) => {
                let _ = self.import_kickstart(&path);
            }
            HostFileSelection::RestoreKickstart(path) => {
                let result = self.supply_restore_kickstart(&path);
                self.show_kickstart_file_result(&result);
            }
        }
    }

    pub(crate) fn pick_library_disks(&mut self) -> Option<Vec<PathBuf>> {
        let paths = self.file_picker.disk_dialog("Add disks").pick_files()?;
        if let Some(path) = paths.first() {
            self.remember_disk_selection(path);
        }
        Some(paths)
    }

    /// Returns the remembered desktop picker locations and successful ROM imports.
    pub fn file_history(&self) -> &FileHistory {
        &self.file_picker.history
    }

    fn remember_disk_selection(&mut self, path: &Path) {
        self.file_picker.history.remember_disk(path);
        self.player.settings_dirty = true;
    }

    pub(crate) fn remember_kickstart_import(&mut self, path: &Path) {
        self.file_picker.history.remember_rom(path);
        self.player.settings_dirty = true;
    }

    /// Supplies explicit external ROM bytes for file restoration without changing the machine.
    pub fn supply_restore_kickstart(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.player.desktop.restore_kickstart = Some(crate::kickstarts::native::read_image(path)?);
        Ok(())
    }

    /// Loads a confirmed desktop disk source through the manual setup path.
    pub fn load_setup_disk(&mut self, drive: usize, path: &Path) {
        let selection = self.read_setup_disk(path);
        self.accept_disk_selection(drive, selection);
    }

    fn read_setup_disk(&mut self, path: &Path) -> crate::disk_import::DiskSelection {
        self.remember_disk_selection(path);
        crate::disk_import::read_disk_path(path)
    }

    /// Imports a confirmed desktop selection into the currently opened library.
    pub fn import_kickstart(&mut self, path: &std::path::Path) -> Result<(), String> {
        let result = self.import_kickstart_file(path);
        self.show_kickstart_file_result(&result);
        result
    }

    fn show_kickstart_file_result(&mut self, result: &Result<(), String>) {
        self.file_error = result.as_ref().err().cloned();
        if let Some(editor) = &mut self.player.editor {
            editor.error.clone_from(&self.file_error);
        }
    }

    pub fn load_state_file(&mut self, path: &Path) {
        self.apply_file_selection(read_state_file(path).map(Some));
    }

    /// Saves an owner-encoded snapshot through the native host file boundary.
    pub fn save_state_file(&mut self, path: &std::path::Path) {
        self.host.queue_effect(
            HostCommand::SaveSnapshot,
            HostEffect::File(FileCompletion::Host(HostFileCompletion::Save(
                path.to_owned(),
            ))),
        );
    }
}

fn read_state_file(path: &Path) -> Result<FileSelection, String> {
    let json = std::fs::read_to_string(path)
        .map_err(|error| format!("Could not load {}: {error}", path.display()))?;
    Ok(FileSelection::State {
        json,
        message: format!("State loaded from {}", path.display()),
    })
}

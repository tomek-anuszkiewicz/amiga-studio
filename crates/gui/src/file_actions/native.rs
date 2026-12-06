//! Desktop disk and Kickstart selection.

use super::{FileAction, FileResult, FileSelection};
use crate::disk_import::DISK_EXTENSIONS;
use crate::EmulatorApp;
use std::path::{Path, PathBuf};

#[path = "history.rs"]
mod history;
pub use history::FileHistory;
use history::STORAGE_KEY;

pub(super) enum HostFileSelection {
    AddKickstart(PathBuf),
    RestoreKickstart(PathBuf),
}

type PickFile = dyn FnMut(rfd::FileDialog) -> Option<PathBuf> + Send + Sync;

#[derive(Default)]
pub struct FilePicker {
    history: FileHistory,
    pick_file_override: Option<Box<PickFile>>,
    pending: Option<FileAction>,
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
            pick_file_override: Some(Box::new(pick_file)),
            ..Self::default()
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
            app.file_picker.pending = Some(action);
            return Ok(None);
        }
        let picker = &mut app.file_picker;
        let mut dialog = rfd::FileDialog::new()
            .set_title(action.title())
            .add_filter("Kickstart", action.extensions());
        if let Some(directory) = picker.history.rom_picker_directory() {
            dialog = dialog.set_directory(directory);
        }
        let path = match &mut picker.pick_file_override {
            Some(pick_file) => pick_file(dialog),
            None => dialog.pick_file(),
        };
        let Some(path) = path else {
            return Ok(None);
        };
        match action {
            FileAction::AddKickstart => Ok(Some(FileSelection::Host(
                HostFileSelection::AddKickstart(path),
            ))),
            FileAction::RestoreKickstart => Ok(Some(FileSelection::Host(
                HostFileSelection::RestoreKickstart(path),
            ))),
        }
    }

    pub(super) fn poll(app: &mut EmulatorApp, ctx: &egui::Context) -> FileResult {
        let Some(action) = app.file_picker.pending.take() else {
            return Ok(None);
        };
        let result = Self::open(app, action);
        if app.file_picker.is_open() {
            ctx.request_repaint_after(crate::host_runtime::HOST_RETRY_DELAY);
        }
        result
    }

    fn pick_library_disks(&mut self) -> Option<Vec<PathBuf>> {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Add disks")
            .add_filter("ADF or archive", DISK_EXTENSIONS);
        if let Some(directory) = self.history.disk_picker_directory() {
            dialog = dialog.set_directory(directory);
        }
        match &mut self.pick_file_override {
            Some(pick_file) => pick_file(dialog).map(|path| vec![path]),
            None => dialog.pick_files(),
        }
    }
}

impl EmulatorApp {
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
        let paths = self.file_picker.pick_library_disks()?;
        if let Some(path) = paths.first() {
            self.file_picker.history.remember_disk(path);
            self.player.settings_dirty = true;
        }
        Some(paths)
    }

    /// Returns the remembered desktop picker locations and successful ROM imports.
    pub fn file_history(&self) -> &FileHistory {
        &self.file_picker.history
    }

    pub(crate) fn remember_kickstart_import(&mut self, path: &Path) {
        self.file_picker.history.remember_rom(path);
        self.player.settings_dirty = true;
    }

    /// Supplies ROM bytes for a local Library restore without changing the machine.
    pub fn supply_restore_kickstart(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.player.desktop.restore_kickstart = Some(crate::kickstarts::native::read_image(path)?);
        Ok(())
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
}

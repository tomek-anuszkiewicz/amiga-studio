//! Host file selection and buffer handoff to the headless session.

use crate::disk_import::{DiskSelection, DISK_EXTENSIONS};
use crate::host_commands::{HostCommand, HostValue};
pub(crate) const TOAST_DURATION_FRAMES: usize = 180;
use crate::EmulatorApp;

#[cfg_attr(target_arch = "wasm32", path = "file_actions/browser.rs")]
#[cfg_attr(not(target_arch = "wasm32"), path = "file_actions/native.rs")]
mod platform;

#[cfg(not(target_arch = "wasm32"))]
pub use platform::FileHistory;
pub(crate) use platform::FilePicker;
use platform::{HostFileCompletion, HostFileSelection};

enum FileSelection {
    State {
        json: String,
        message: String,
    },
    #[cfg(target_arch = "wasm32")]
    Disks {
        drive: usize,
        selection: DiskSelection,
    },
    Host(HostFileSelection),
}

type FileResult = Result<Option<FileSelection>, String>;

#[derive(Clone, Copy, Debug)]
pub(crate) enum FileAction {
    State,
    AddKickstart,
    #[cfg(not(target_arch = "wasm32"))]
    RestoreKickstart,
    SetupDisk(usize),
}

impl FileAction {
    fn title(self) -> &'static str {
        match self {
            Self::State => "Load State from File",
            Self::AddKickstart => "Add Kickstart",
            #[cfg(not(target_arch = "wasm32"))]
            Self::RestoreKickstart => "Supply Kickstart for restore",
            Self::SetupDisk(_) => "Select disk for Setup",
        }
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::State => &["json"],
            Self::AddKickstart => &["rom", "bin"],
            #[cfg(not(target_arch = "wasm32"))]
            Self::RestoreKickstart => &["rom", "bin"],
            Self::SetupDisk(_) => DISK_EXTENSIONS,
        }
    }
}

#[derive(Debug)]
pub(crate) enum FileCompletion {
    State(String),
    QuickLoad,
    Host(HostFileCompletion),
    QuickSave,
}

#[derive(Debug)]
pub(crate) struct DriveDiskChoice {
    pub(crate) drive: usize,
    pub(crate) selection: DiskSelection,
}

impl EmulatorApp {
    pub(crate) fn accept_disk_selection(&mut self, drive: usize, mut selection: DiskSelection) {
        self.player.drive_disk_choice = None;
        self.file_error = None;
        match selection.images.len() {
            0 => {}
            1 => {
                if let Some(image) = selection.images.pop() {
                    self.select_setup_disk(drive, image);
                }
            }
            _ => {
                self.player.drive_disk_choice = Some(DriveDiskChoice { drive, selection });
                return;
            }
        }
        if !selection.issues.is_empty() {
            self.file_error = Some(selection.issues.join("\n"));
        }
    }

    fn prepare_state_import(
        &self,
        json: String,
        message: String,
    ) -> Result<(HostCommand, FileCompletion), String> {
        let saved = save_state::SaveState::from_json(&json).map_err(|error| error.to_string())?;
        let association = &saved.header.association;
        self.validate_current_input()?;
        let (media, effect) = self.prepare_restore_media(association, message)?;
        Ok((
            HostCommand::RestorePlayer {
                json,
                media,
                game_id: saved.header.association.game_id,
                ports: self.current_control_ports(),
                resume: false,
                start: false,
            },
            effect,
        ))
    }

    pub(crate) fn validate_current_input(&self) -> Result<(), String> {
        if let Some(configuration) = self.current_input_configuration() {
            configuration
                .controls
                .validate(self.player.current_mappings())?;
            self.host_sources_available(&configuration.controls)?;
        }
        Ok(())
    }

    pub(crate) fn current_input_configuration(
        &self,
    ) -> Option<&crate::player_config::NamedConfiguration> {
        self.player
            .active_configuration
            .as_ref()
            .or_else(|| self.player.catalog.selected())
    }

    pub(crate) fn current_control_ports(&self) -> [save_state::launch::DeviceKind; 2] {
        self.current_input_configuration()
            .map_or(self.host.status.ports, |c| {
                c.controls.ports.each_ref().map(|p| p.device)
            })
    }

    pub(crate) fn open_setup_disk(&mut self, drive: usize) {
        self.player.captured = false;
        self.player.drive_disk_choice = None;
        self.open_file_dialog(FileAction::SetupDisk(drive));
    }

    pub(crate) fn open_load_state_dialog(&mut self) {
        self.open_file_dialog(FileAction::State);
    }

    pub(crate) fn open_file_dialog(&mut self, action: FileAction) {
        let result = FilePicker::open(self, action);
        self.apply_file_selection(result);
    }

    pub(crate) fn open_save_state_dialog(&mut self) {
        FilePicker::save(self);
    }

    pub(crate) fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let result = FilePicker::poll(self, ctx);
        self.apply_file_selection(result);
    }

    fn apply_file_selection(&mut self, result: FileResult) {
        match result {
            Ok(Some(FileSelection::State { json, message })) => {
                match self.prepare_state_import(json, message) {
                    Ok((command, effect)) => self
                        .host
                        .queue_effect(command, crate::app_host::HostEffect::File(effect)),
                    Err(error) => self.file_error = Some(error),
                }
            }
            #[cfg(target_arch = "wasm32")]
            Ok(Some(FileSelection::Disks { drive, selection })) => {
                self.accept_disk_selection(drive, selection);
            }
            Ok(Some(FileSelection::Host(selection))) => self.accept_host_file_selection(selection),
            Ok(None) => {}
            Err(error) => self.file_error = Some(error),
        }
    }

    pub(crate) fn complete_file_action(
        &mut self,
        action: FileCompletion,
        value: Result<HostValue, String>,
        ctx: &egui::Context,
    ) {
        if matches!(
            action,
            FileCompletion::QuickLoad | FileCompletion::QuickSave
        ) {
            self.player.busy = false;
        }
        if let Err(error) = value {
            self.file_error = Some(format!("Could not complete file action: {error}"));
            return;
        }
        if let Ok(HostValue::PlayerRestored(association)) = &value {
            if matches!(action, FileCompletion::State(_) | FileCompletion::QuickLoad) {
                for id in association.mounted.iter().flatten() {
                    if !self.player.disks.iter().any(|disk| &disk.id == id) {
                        let selected = self.player.setup_disks.iter().find(|disk| &disk.id == id);
                        self.player.disks.push(selected.cloned().unwrap_or_else(|| {
                            crate::player::SessionDisk {
                                id: id.clone(),
                                label: id.clone(),
                                bytes: None,
                                file: None,
                            }
                        }));
                    }
                }
            }
            self.player.mounted = association.mounted.clone();
            self.player.captured = false;
        }
        self.file_error = None;
        match action {
            FileCompletion::State(message) => {
                for disk in &self.player.setup_disks {
                    if !self.player.disks.iter().any(|entry| entry.id == disk.id) {
                        self.player.disks.push(disk.clone());
                    }
                }
                if self.player.active_configuration.is_none() {
                    self.player.activate_selected_configuration();
                }
                self.state_loaded(message);
                self.sync_session_title(ctx);
            }
            FileCompletion::QuickLoad => {
                self.state_loaded("Quicksave restored".into());
            }
            FileCompletion::QuickSave => {
                self.toast_message = Some(("Progress saved".into(), TOAST_DURATION_FRAMES));
            }
            FileCompletion::Host(action) => self.complete_host_file_action(action, value, ctx),
        }
    }

    fn state_loaded(&mut self, message: String) {
        #[cfg(not(target_arch = "wasm32"))]
        self.clear_restored_inspection();
        self.file_error = None;
        self.toast_message = Some((message, TOAST_DURATION_FRAMES));
    }
}

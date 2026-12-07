//! Disk and Kickstart selection on the current host.

#[cfg(target_arch = "wasm32")]
use crate::disk_import::{DiskSelection, DISK_EXTENSIONS};
use crate::EmulatorApp;

#[cfg_attr(target_arch = "wasm32", path = "file_actions/browser.rs")]
#[cfg_attr(not(target_arch = "wasm32"), path = "file_actions/native.rs")]
mod platform;

#[cfg(target_arch = "wasm32")]
pub(crate) use platform::FilePicker;
use platform::HostFileSelection;
#[cfg(not(target_arch = "wasm32"))]
pub use platform::{FileDialogMode, FileHistory, FilePicker};

enum FileSelection {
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
    AddKickstart,
    #[cfg(not(target_arch = "wasm32"))]
    RestoreKickstart,
    #[cfg(target_arch = "wasm32")]
    SetupDisk(usize),
}

impl FileAction {
    fn title(self) -> &'static str {
        match self {
            Self::AddKickstart => "Add Kickstart",
            #[cfg(not(target_arch = "wasm32"))]
            Self::RestoreKickstart => "Supply Kickstart for restore",
            #[cfg(target_arch = "wasm32")]
            Self::SetupDisk(_) => "Select disk for Setup",
        }
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::AddKickstart => &["rom", "bin"],
            #[cfg(not(target_arch = "wasm32"))]
            Self::RestoreKickstart => &["rom", "bin"],
            #[cfg(target_arch = "wasm32")]
            Self::SetupDisk(_) => DISK_EXTENSIONS,
        }
    }
}

#[derive(Debug)]
#[cfg(target_arch = "wasm32")]
pub(crate) struct DriveDiskChoice {
    pub(crate) drive: usize,
    pub(crate) selection: DiskSelection,
}

impl EmulatorApp {
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn accept_disk_selection(&mut self, drive: usize, mut selection: DiskSelection) {
        self.player.manual_setup.disk_choice = None;
        self.file_error = None;
        match selection.images.len() {
            0 => {}
            1 => {
                if let Some(image) = selection.images.pop() {
                    self.select_setup_disk(drive, image);
                }
            }
            _ => {
                self.player.manual_setup.disk_choice = Some(DriveDiskChoice { drive, selection });
                return;
            }
        }
        if !selection.issues.is_empty() {
            self.file_error = Some(selection.issues.join("\n"));
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn open_setup_disk(&mut self, drive: usize) {
        self.player.captured = false;
        self.player.manual_setup.disk_choice = None;
        self.open_file_dialog(FileAction::SetupDisk(drive));
    }

    pub(crate) fn open_file_dialog(&mut self, action: FileAction) {
        let result = FilePicker::open(self, action);
        self.apply_file_selection(result);
    }

    pub(crate) fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let result = FilePicker::poll(self, ctx);
        self.apply_file_selection(result);
    }

    fn apply_file_selection(&mut self, result: FileResult) {
        match result {
            #[cfg(target_arch = "wasm32")]
            Ok(Some(FileSelection::Disks { drive, selection })) => {
                self.accept_disk_selection(drive, selection);
            }
            Ok(Some(FileSelection::Host(selection))) => self.accept_host_file_selection(selection),
            Ok(None) => {}
            Err(error) => self.file_error = Some(error),
        }
    }
}

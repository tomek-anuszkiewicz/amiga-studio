//! Native disk and Kickstart selection.

use crate::EmulatorApp;

mod native;

use native::HostFileSelection;
pub use native::{FileDialogMode, FileHistory, FilePicker};

enum FileSelection {
    Host(HostFileSelection),
}

type FileResult = Result<Option<FileSelection>, String>;

#[derive(Clone, Copy, Debug)]
pub(crate) enum FileAction {
    AddKickstart,
    RestoreKickstart,
}

impl FileAction {
    fn title(self) -> &'static str {
        match self {
            Self::AddKickstart => "Add Kickstart",
            Self::RestoreKickstart => "Supply Kickstart for restore",
        }
    }

    fn extensions(self) -> &'static [&'static str] {
        &["rom", "bin"]
    }
}

impl EmulatorApp {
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
            Ok(Some(FileSelection::Host(selection))) => self.accept_host_file_selection(selection),
            Ok(None) => {}
            Err(error) => self.file_error = Some(error),
        }
    }
}

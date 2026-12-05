//! Browser page title and media sources for Manual setup and saves.

use super::{PlayerEffect, PlayerScreen, PlayerState, SessionDisk};
use crate::host_commands::{GameStartup, RestoreMedia};
use crate::player_config::NamedConfiguration;
use crate::EmulatorApp;

#[derive(Clone, Copy)]
pub struct View;
pub const GAME: View = View;
pub(super) const KEEP_BYTES_WITH_FILE: bool = true;

#[derive(Debug)]
pub struct LaunchTarget;

#[wasm_bindgen::prelude::wasm_bindgen(module = "/src/file_actions/browser_files.js")]
extern "C" {
    fn disk_selection_prefix() -> String;
}

pub(super) fn manual_disk_id(index: usize) -> String {
    format!("{}{index}", disk_selection_prefix())
}

impl PlayerState {
    pub(super) fn restore_roms(&self) -> Vec<save_state::SourceImage> {
        self.kickstarts
            .iter()
            .map(crate::kickstarts::Entry::source_image)
            .collect()
    }

    pub(super) fn prepare_manual_restore(&self, media: &mut RestoreMedia) {
        media.browser_selection_prefix = disk_selection_prefix();
    }

    pub(super) fn manual_session(&self) -> bool {
        true
    }

    pub(crate) fn is_active_library(&self) -> bool {
        true
    }

    pub(super) fn remember_active_library(&mut self) {}

    pub(super) fn manual_rom_ready(&self, configuration: &NamedConfiguration) -> bool {
        let reference = self.manual_kickstart(configuration);
        self.kickstarts
            .iter()
            .any(|entry| entry.matches_reference(reference))
    }

    pub(super) fn load_manual_rom(
        &self,
        configuration: &NamedConfiguration,
    ) -> Result<save_state::SourceImage, String> {
        let reference = self.manual_kickstart(configuration);
        self.kickstarts
            .iter()
            .find(|entry| entry.matches_reference(reference))
            .map(crate::kickstarts::Entry::source_image)
            .ok_or_else(|| {
                "Add the Kickstart in Configurations and choose it in Manual setup".to_owned()
            })
    }

    pub(super) fn manual_launch_target(&self) -> LaunchTarget {
        LaunchTarget
    }
}

impl PlayerEffect {
    pub(super) fn keeps_capture(&self) -> bool {
        false
    }

    pub(super) fn operation_error(&self, error: String) -> String {
        error
    }
}

impl EmulatorApp {
    pub(super) fn apply_player_view(&mut self, _mode: View) {}

    pub(super) fn prepare_configuration_screen(&mut self) {}

    pub(super) fn refresh_screen_kickstarts(&mut self, _screen: PlayerScreen) {}

    pub(super) fn finish_entering_player_screen(&mut self, _screen: PlayerScreen, _mode: View) {}

    pub(super) fn associate_player_launch(&mut self, _target: LaunchTarget) {}

    pub(super) fn finish_player_launch(&mut self) {}

    pub(crate) fn sync_session_title(&self, _ctx: &egui::Context) {
        // eframe's browser backend leaves document.title alone.
        if let Some(document) = web_sys::window().and_then(|window| window.document()) {
            document.set_title(crate::app::APPLICATION_TITLE);
        }
    }

    pub(super) fn library_session_disk(&self, _id: &str) -> Result<Option<SessionDisk>, String> {
        Ok(None)
    }

    pub(super) fn library_startup_disks(&self) -> Result<Option<GameStartup>, String> {
        Ok(None)
    }

    pub(super) fn try_library_quicksave(&mut self) -> bool {
        false
    }

    pub(super) fn try_library_quick_load(&mut self) -> bool {
        false
    }

    pub(super) fn library_quicksave_available(&self) -> Option<bool> {
        None
    }

    pub(crate) fn editing_save_description(&self) -> bool {
        false
    }

    pub(super) fn manual_library_ready(&self) -> bool {
        true
    }
}

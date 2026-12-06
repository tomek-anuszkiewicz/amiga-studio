//! Browser page title and media sources for Manual setup and saves.

use super::{PlayerScreen, PlayerState, SessionDisk};
use crate::host_commands::{GameStartup, RestoreMedia};
use crate::player_config::NamedConfiguration;
use crate::EmulatorApp;

#[derive(Clone, Copy)]
pub struct View;
pub const GAME: View = View;

#[derive(Debug, Default)]
pub struct ManualSetup {
    pub(crate) kickstart: Option<String>,
    pub(crate) disks: Vec<SessionDisk>,
    pub(crate) mounted: [Option<String>; config::FLOPPY_DRIVE_COUNT],
    pub(crate) disk_choice: Option<crate::file_actions::DriveDiskChoice>,
}

impl PlayerState {
    pub(super) fn manual_restore_media(&self) -> RestoreMedia {
        let mut media = RestoreMedia {
            manual_assignments: self.manual_setup.mounted.clone(),
            ..Default::default()
        };
        for disk in self.manual_setup.disks.iter().chain(&self.disks) {
            if let Some(file) = &disk.file {
                if !media.disk_files.iter().any(|(id, _)| *id == disk.id) {
                    media.disk_files.push((disk.id.clone(), file.clone()));
                }
            }
            if let Some(bytes) = &disk.bytes {
                if !media.disks.iter().any(|(id, _)| *id == disk.id) {
                    media.disks.push((
                        disk.id.clone(),
                        save_state::SourceImage {
                            name: Some(disk.label.clone()),
                            bytes: bytes.clone(),
                        },
                    ));
                }
            }
        }
        media
    }

    pub(crate) fn is_active_library(&self) -> bool {
        true
    }

    pub(crate) fn manual_kickstart<'a>(&'a self, configuration: &'a NamedConfiguration) -> &'a str {
        self.manual_setup
            .kickstart
            .as_deref()
            .unwrap_or(&configuration.launch.rom)
    }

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
}

impl EmulatorApp {
    pub(super) fn apply_player_view(&mut self, _mode: View) {}

    pub(super) fn prepare_configuration_screen(&mut self) {}

    pub(super) fn refresh_screen_kickstarts(&mut self, _screen: PlayerScreen) {}

    pub(super) fn finish_entering_player_screen(&mut self, _screen: PlayerScreen, _mode: View) {}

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
}

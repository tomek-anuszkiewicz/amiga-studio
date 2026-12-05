//! Player navigation and pending operations; one host owner retains the machine.

use crate::app_host::HostEffect;
use crate::host_commands::{HostCommand, HostValue};
use crate::player_config::{ConfigurationCatalog, JoystickMapping, NamedConfiguration};
use crate::EmulatorApp;

#[cfg(not(target_arch = "wasm32"))]
mod active_library;
#[cfg(not(target_arch = "wasm32"))]
mod library_launch;
mod manual_setup;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod save_catalog;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod start_states;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(target_arch = "wasm32")]
use browser as platform;
#[cfg(not(target_arch = "wasm32"))]
use desktop as platform;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use desktop::MissingConfiguration;
pub(crate) use platform::View as PlayerView;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayerScreen {
    Library,
    Setup,
    Configuration,
    #[default]
    Session,
}

#[derive(Debug, Clone)]
pub struct SessionDisk {
    pub id: String,
    pub label: String,
    pub bytes: Option<Vec<u8>>,
    pub file: Option<crate::host_commands::DiskFile>,
}

#[derive(Debug, Default)]
pub struct PlayerState {
    #[cfg(not(target_arch = "wasm32"))]
    pub desktop: desktop::Player,
    pub(crate) drive_activity:
        [crate::layout::game::drive_activity::DriveActivity; config::FLOPPY_DRIVE_COUNT],
    pub screen: PlayerScreen,
    pub catalog: ConfigurationCatalog,
    pub editor: Option<crate::configuration_edit::ConfigurationEdit>,
    pub(crate) settings_dirty: bool,
    pub(crate) kickstarts: Vec<crate::kickstarts::Entry>,
    pub(crate) manual_kickstart: Option<String>,
    pub(crate) manage_kickstarts: bool,
    pub(crate) delete_kickstart: Option<String>,
    pub disks: Vec<SessionDisk>,
    pub setup_disks: Vec<SessionDisk>,
    pub(crate) drive_disk_choice: Option<crate::file_actions::DriveDiskChoice>,
    pub setup_mounted: [Option<String>; 4],
    pub mounted: [Option<String>; 4],
    pub active_configuration: Option<NamedConfiguration>,
    pub active_mappings: Vec<JoystickMapping>,
    pub captured: bool,
    pub initial_error: bool,
    pub busy: bool,
    pub gamepads: Vec<crate::input_mapping::GamepadInfo>,
}

#[derive(Debug)]
pub(crate) enum PlayerEffect {
    Launch {
        configuration: NamedConfiguration,
        mappings: Vec<JoystickMapping>,
        disks: Vec<SessionDisk>,
        association: save_state::SaveAssociation,
        initial_state: bool,
        target: platform::LaunchTarget,
    },
    Mount {
        drive: usize,
        id: Option<String>,
    },
    DiskControl,
    Reset,
    #[cfg(not(target_arch = "wasm32"))]
    QuickSave {
        game: crate::game_library::LibraryGame,
    },
}

impl PlayerState {
    pub(crate) fn manual_kickstart<'a>(&'a self, configuration: &'a NamedConfiguration) -> &'a str {
        self.manual_kickstart
            .as_deref()
            .unwrap_or(&configuration.launch.rom)
    }

    pub(crate) fn restore_media(&self) -> crate::host_commands::RestoreMedia {
        crate::host_commands::RestoreMedia {
            roms: self.restore_roms(),
            ..Default::default()
        }
    }

    pub(crate) fn manual_restore_media(
        &self,
        include_roms: bool,
    ) -> crate::host_commands::RestoreMedia {
        let mut media = if include_roms {
            self.restore_media()
        } else {
            crate::host_commands::RestoreMedia::default()
        };
        media.remap_manual_ids = true;
        media.manual_assignments.clone_from(&self.setup_mounted);
        self.prepare_manual_restore(&mut media);
        let manual_session = self.manual_session();
        for disk in self
            .setup_disks
            .iter()
            .chain(self.disks.iter().filter(|_| manual_session))
        {
            if let Some(file) = &disk.file {
                if !media.disk_files.iter().any(|(id, _)| *id == disk.id) {
                    media.disk_files.push((disk.id.clone(), file.clone()));
                }
                if !platform::KEEP_BYTES_WITH_FILE {
                    continue;
                }
            }
            if !media.disks.iter().any(|(id, _)| *id == disk.id) {
                if let Some(bytes) = &disk.bytes {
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

    pub(crate) fn current_mappings(&self) -> &[JoystickMapping] {
        if self.active_configuration.is_some() {
            &self.active_mappings
        } else {
            &self.catalog.mappings
        }
    }

    /// Records the profile, mappings and library used by a new session.
    pub fn activate_selected_configuration(&mut self) {
        self.active_configuration = self.catalog.selected().cloned();
        self.active_mappings = self.catalog.mappings.clone();
        self.remember_active_library();
    }
}

impl EmulatorApp {
    pub fn navigate_player(&mut self, screen: PlayerScreen) {
        self.player.captured = false;
        self.host.queue(HostCommand::Pause);
        if self.guard_configuration_navigation(screen) {
            return;
        }
        self.enter_player_screen(screen, platform::GAME);
    }

    pub(crate) fn enter_player_screen(&mut self, screen: PlayerScreen, mode: platform::View) {
        if screen == PlayerScreen::Session && self.player.active_configuration.is_some() {
            if let Err(error) = self.validate_current_input() {
                self.file_error = Some(error);
                if self.player.editor.is_none() {
                    self.begin_configuration_edit();
                }
                self.player.screen = PlayerScreen::Configuration;
                self.apply_player_view(platform::GAME);
                return;
            }
        }
        if screen == PlayerScreen::Configuration && self.player.editor.is_none() {
            self.prepare_configuration_screen();
            self.begin_configuration_edit();
        }
        self.refresh_screen_kickstarts(screen);
        if screen != PlayerScreen::Configuration {
            self.player.editor = None;
            self.player.manage_kickstarts = false;
            self.player.delete_kickstart = None;
        }
        self.player.screen = screen;
        self.finish_entering_player_screen(screen, mode);
    }

    pub(crate) fn complete_player(
        &mut self,
        effect: PlayerEffect,
        value: Result<HostValue, String>,
        ctx: &egui::Context,
    ) {
        self.player.busy = false;
        let value = match value {
            Ok(value) => value,
            Err(error) => {
                self.file_error = Some(match effect {
                    PlayerEffect::Launch { initial_state, .. } => {
                        self.player.initial_error = initial_state;
                        error
                    }
                    _ => effect.operation_error(error),
                });
                return;
            }
        };
        self.player.captured &= effect.keeps_capture();
        self.file_error = None;
        match effect {
            PlayerEffect::Launch {
                configuration,
                mappings,
                disks,
                mut association,
                initial_state: _,
                target,
            } => {
                if let HostValue::PlayerRestored(restored) = value {
                    association = restored;
                }
                self.player.active_configuration = Some(configuration);
                self.player.active_mappings = mappings;
                self.player.disks = disks;
                self.player.mounted = association.mounted;
                self.associate_player_launch(target);
                self.player.screen = PlayerScreen::Session;
                self.player.initial_error = false;
                self.sync_session_title(ctx);
                self.finish_player_launch();
            }
            PlayerEffect::Mount { drive, id } => self.player.mounted[drive] = id,
            PlayerEffect::DiskControl => {}
            PlayerEffect::Reset => {
                if let HostValue::PlayerReset(mounted) = value {
                    self.player.mounted = mounted;
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            PlayerEffect::QuickSave { game } => self.finish_library_quicksave(game, value),
        }
    }

    pub(crate) fn host_sources_available(
        &self,
        configuration: &crate::player_config::ControlConfiguration,
    ) -> Result<(), String> {
        for port in &configuration.ports {
            if let crate::player_config::InputSource::Gamepad { identity, .. } = &port.source {
                if self
                    .player
                    .gamepads
                    .iter()
                    .filter(|pad| &pad.identity == identity)
                    .count()
                    != 1
                {
                    return Err("A selected controller is unavailable or ambiguous. Reassign its current connection in Configurations.".into());
                }
            }
        }
        Ok(())
    }

    pub(crate) fn mount_player_disk(&mut self, drive: usize, id: Option<String>) {
        let lookup = || -> Result<Option<SessionDisk>, String> {
            let Some(id) = &id else { return Ok(None) };
            if let Some(disk) = self.library_session_disk(id)? {
                return Ok(Some(disk));
            }
            self.player
                .disks
                .iter()
                .find(|disk| &disk.id == id)
                .cloned()
                .map(Some)
                .ok_or_else(|| "Disk is unavailable; return to setup".into())
        };
        let disk = match lookup() {
            Ok(disk) => disk,
            Err(error) => {
                self.file_error = Some(error);
                return;
            }
        };
        let (bytes, name, file) = disk.map_or((None, None, None), |disk| {
            (disk.bytes, Some(disk.label), disk.file)
        });
        self.player.captured = false;
        self.player.busy = true;
        self.host.queue_effect(
            HostCommand::MountDisk {
                drive,
                bytes,
                disk_id: id.clone(),
                name,
                file,
            },
            HostEffect::Player(PlayerEffect::Mount { drive, id }),
        );
    }

    pub(crate) fn queue_player_disk_control(&mut self, command: HostCommand) {
        self.player.busy = true;
        self.host
            .queue_effect(command, HostEffect::Player(PlayerEffect::DiskControl));
    }

    pub(crate) fn reset_player(&mut self) {
        let startup = match self.library_startup_disks() {
            Ok(startup) => startup,
            Err(error) => {
                self.file_error = Some(error);
                return;
            }
        };
        self.player.busy = true;
        self.host.queue_effect(
            HostCommand::ResetPlayer(startup),
            HostEffect::Player(PlayerEffect::Reset),
        );
    }

    pub(crate) fn quick_save(&mut self) {
        if self.player.busy {
            return;
        }
        if self.try_library_quicksave() {
            return;
        }
        self.player.busy = true;
        self.host.queue_effect(
            HostCommand::QuickSave,
            HostEffect::File(crate::file_actions::FileCompletion::QuickSave),
        );
    }

    pub(crate) fn quick_load(&mut self) {
        if self.try_library_quick_load() {
            return;
        }
        if !self.quick_load_available() {
            return;
        }
        if let Err(error) = self.validate_current_input() {
            self.file_error = Some(error);
            return;
        }
        self.player.busy = true;
        self.host.queue_effect(
            HostCommand::QuickLoad {
                media: self.player.manual_restore_media(false),
                ports: self.current_control_ports(),
            },
            HostEffect::File(crate::file_actions::FileCompletion::QuickLoad),
        );
    }

    pub(crate) fn quick_load_available(&self) -> bool {
        if self.player.busy {
            return false;
        }
        self.library_quicksave_available()
            .unwrap_or(self.host.status.has_quicksave)
    }
}

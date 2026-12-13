//! Player navigation and pending operations; one host owner retains the machine.

use crate::host_commands::{HostCommand, HostValue};
use crate::player_config::{ConfigurationCatalog, JoystickMapping, NamedConfiguration};
use crate::runtime::HostEffect;
use crate::EmulatorApp;
use exchange::machine_config::FLOPPY_DRIVE_COUNT;
use exchange::save_metadata::SaveAssociation;

#[cfg(not(target_arch = "wasm32"))]
mod active_library;
#[cfg(not(target_arch = "wasm32"))]
mod library_launch;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod save_catalog;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod start_states;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
use browser as platform;
#[cfg(not(target_arch = "wasm32"))]
use native as platform;
pub(crate) use platform::View as PlayerView;

const TOAST_DURATION_FRAMES: usize = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayerScreen {
    Library,
    Configuration,
    #[default]
    Session,
}

#[derive(Debug, Clone)]
pub struct SessionDisk {
    pub id: String,
    pub label: String,
    pub read_only: bool,
    pub bytes: Option<Vec<u8>>,
    pub file: Option<exchange::media::DiskSource>,
}

/// Real running time since the last Game autosave. The first observation after
/// a pause accounts for the time spent playing up to that observation.
#[derive(Debug, Default)]
pub(crate) struct AutosaveClock {
    previous: Option<f64>,
    elapsed: f64,
}

impl AutosaveClock {
    const INTERVAL: f64 = 10.0;

    pub(crate) fn tick(&mut self, now: f64, running: bool) -> bool {
        if let Some(previous) = self.previous.take() {
            self.elapsed += (now - previous).max(0.0);
        }
        self.previous = running.then_some(now);
        running && self.elapsed >= Self::INTERVAL
    }

    pub(crate) fn started(&mut self) {
        self.elapsed %= Self::INTERVAL;
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Default)]
pub struct PlayerState {
    pub(crate) autosave: AutosaveClock,
    #[cfg(not(target_arch = "wasm32"))]
    pub native: native::Player,
    #[cfg(target_arch = "wasm32")]
    pub(crate) browser: browser::PackagedPlayer,
    pub(crate) drive_activity:
        [crate::layout::game::drive_activity::DriveActivity; FLOPPY_DRIVE_COUNT],
    pub screen: PlayerScreen,
    pub catalog: ConfigurationCatalog,
    pub editor: Option<crate::configuration_edit::ConfigurationEdit>,
    pub(crate) settings_dirty: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) kickstarts: Vec<crate::kickstarts::Entry>,
    pub(crate) manage_kickstarts: bool,
    pub(crate) delete_kickstart: Option<String>,
    pub disks: Vec<SessionDisk>,
    pub mounted: [Option<String>; 4],
    pub active_configuration: Option<NamedConfiguration>,
    pub active_mappings: Vec<JoystickMapping>,
    pub captured: bool,
    pub busy: bool,
    pub gamepads: Vec<crate::input_mapping::GamepadInfo>,
}

#[derive(Debug)]
pub(crate) enum PlayerEffect {
    Launch {
        configuration: NamedConfiguration,
        mappings: Vec<JoystickMapping>,
        disks: Vec<SessionDisk>,
        association: SaveAssociation,
        #[cfg(not(target_arch = "wasm32"))]
        target: native::LaunchTarget,
    },
    Mount {
        drive: usize,
        id: Option<String>,
    },
    DiskControl,
    Reset,
    #[cfg(target_arch = "wasm32")]
    PackageSave(&'static str),
    LocalQuickSave,
    LocalQuickLoad,
    #[cfg(not(target_arch = "wasm32"))]
    LibraryProgress {
        game: crate::game_library::LibraryGame,
        kind: crate::game_library::SaveKind,
    },
}

impl PlayerEffect {
    fn keeps_capture(&self) -> bool {
        match self {
            #[cfg(target_arch = "wasm32")]
            Self::PackageSave(_) => true,
            Self::LocalQuickSave => true,
            #[cfg(not(target_arch = "wasm32"))]
            Self::LibraryProgress { .. } => true,
            _ => false,
        }
    }

    fn operation_error(&self, error: String) -> String {
        match self {
            Self::LocalQuickSave => format!("Could not capture quicksave: {error}"),
            Self::LocalQuickLoad => format!("Could not restore quicksave: {error}"),
            _ => error,
        }
    }
}

impl PlayerState {
    pub(crate) fn current_mappings(&self) -> &[JoystickMapping] {
        if self.active_configuration.is_some() {
            &self.active_mappings
        } else {
            &self.catalog.mappings
        }
    }
}

impl EmulatorApp {
    pub fn navigate_player(&mut self, screen: PlayerScreen) {
        self.player.captured = false;
        if self.guard_configuration_navigation(screen) {
            return;
        }
        if self.player.screen == PlayerScreen::Session && screen != PlayerScreen::Session {
            self.host.queue(HostCommand::PauseForNavigation);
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
            Ok(HostValue::MediaPreparationCanceled) => return,
            Ok(value) => value,
            Err(error) => {
                #[cfg(target_arch = "wasm32")]
                if let PlayerEffect::PackageSave(slot) = &effect {
                    self.player.browser.autosaving = false;
                    self.record_storage_failure(crate::host_commands::StorageFailure::unpublished(
                        format!("Capture {slot} save"),
                        error,
                    ));
                    return;
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let PlayerEffect::LibraryProgress { kind, .. } = &effect {
                    self.record_storage_failure(crate::host_commands::StorageFailure::unpublished(
                        kind.operation(),
                        format!("Could not capture progress: {error}"),
                    ));
                    return;
                }
                self.file_error = Some(effect.operation_error(error));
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
                #[cfg(not(target_arch = "wasm32"))]
                target,
            } => {
                let restored = matches!(value, HostValue::PlayerRestored(_));
                if let HostValue::PlayerRestored(restored) = value {
                    association = restored;
                }
                self.player.active_configuration = Some(configuration);
                self.player.active_mappings = mappings;
                self.player.disks = disks;
                self.player.mounted = association.mounted;
                #[cfg(not(target_arch = "wasm32"))]
                self.associate_player_launch(target);
                self.player.screen = PlayerScreen::Session;
                self.sync_session_title(ctx);
                self.finish_player_launch(restored);
            }
            PlayerEffect::Mount { drive, id } => {
                self.player.mounted[drive] = id;
            }
            PlayerEffect::DiskControl => {}
            PlayerEffect::Reset => {
                if let HostValue::PlayerReset(mounted) = value {
                    self.player.mounted = mounted;
                    #[cfg(target_arch = "wasm32")]
                    {
                        self.player.screen = PlayerScreen::Session;
                    }
                }
            }
            #[cfg(target_arch = "wasm32")]
            PlayerEffect::PackageSave(slot) => {
                if let HostValue::Snapshot(snapshot) = value {
                    self.store_package_save(slot, &snapshot);
                }
            }
            PlayerEffect::LocalQuickSave => {
                self.toast_message = Some(("Progress saved".into(), TOAST_DURATION_FRAMES));
            }
            PlayerEffect::LocalQuickLoad => self.finish_local_quick_load(value),
            #[cfg(not(target_arch = "wasm32"))]
            PlayerEffect::LibraryProgress { game, kind } => {
                self.finish_library_progress(game, kind, value)
            }
        }
    }

    fn finish_local_quick_load(&mut self, value: HostValue) {
        if let HostValue::PlayerRestored(association) = value {
            for id in association.mounted.iter().flatten() {
                if self.player.disks.iter().any(|disk| &disk.id == id) {
                    continue;
                }
                self.player.disks.push(SessionDisk {
                    id: id.clone(),
                    label: id.clone(),
                    read_only: true,
                    bytes: None,
                    file: None,
                });
            }
            self.player.mounted = association.mounted;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.invalidate_inspection();
            self.studio.disassembly_view_addr = None;
        }
        self.toast_message = Some(("Quicksave restored".into(), TOAST_DURATION_FRAMES));
    }

    fn current_input_configuration(&self) -> Option<&NamedConfiguration> {
        self.player
            .active_configuration
            .as_ref()
            .or_else(|| self.player.catalog.selected())
    }

    fn validate_current_input(&self) -> Result<(), String> {
        if let Some(configuration) = self.current_input_configuration() {
            crate::player_config::validate_controls(
                &configuration.controls,
                self.player.current_mappings(),
            )?;
            self.host_sources_available(&configuration.controls)?;
        }
        Ok(())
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
        let selection = id
            .as_ref()
            .and_then(|id| self.player.disks.iter().find(|disk| &disk.id == id));
        let name = selection.map(|disk| disk.label.clone());
        #[cfg(not(target_arch = "wasm32"))]
        let library_command = self
            .player
            .native
            .active_game
            .as_ref()
            .zip(id.as_ref())
            .map(|(game, disk_id)| HostCommand::MountLibraryDisk {
                drive,
                game_id: self.host.disk_host.register_library_game(game.location()),
                disk_id: disk_id.clone(),
                name: name.clone(),
            });
        let direct_mount = || HostCommand::MountDisk {
            drive,
            disk_id: id.clone(),
            name,
            prepared: None,
            file: selection.and_then(|disk| {
                disk.file.or_else(|| {
                    disk.bytes.clone().map(|bytes| {
                        crate::disk_storage::disk_image(bytes, Some(disk.label.clone()))
                    })
                })
            }),
            read_only: selection.is_none_or(|disk| disk.read_only),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let command = library_command.unwrap_or_else(direct_mount);
        #[cfg(target_arch = "wasm32")]
        let command = direct_mount();
        self.player.captured = false;
        self.player.busy = true;
        self.host.queue_effect(
            command,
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
            HostEffect::Player(PlayerEffect::LocalQuickSave),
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
        let ports =
            self.current_input_configuration()
                .map_or(self.host.status.ports, |configuration| {
                    configuration
                        .controls
                        .ports
                        .each_ref()
                        .map(|port| port.device)
                });
        self.player.busy = true;
        self.host.queue_effect(
            HostCommand::QuickLoad {
                media: Default::default(),
                ports,
            },
            HostEffect::Player(PlayerEffect::LocalQuickLoad),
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

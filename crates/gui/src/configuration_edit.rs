//! Catalog transaction and stopped owner coordination for the configuration screen.

use crate::app_host::HostEffect;
use crate::configuration_bindings::BindingRecording;
use crate::host_commands::{HostCommand, HostValue};
use crate::input_mapping::GamepadRecording;
use crate::player::{PlayerScreen, PlayerView};
use crate::player_config::ConfigurationCatalog;
use crate::EmulatorApp;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
use browser as platform;
#[cfg(not(target_arch = "wasm32"))]
use native as platform;

#[derive(Debug)]
pub struct ConfigurationEdit {
    pub catalog: ConfigurationCatalog,
    baseline: ConfigurationCatalog,
    pub transaction: platform::Transaction,
    pub(crate) recording: Option<BindingRecording>,
    pub(crate) mapping_controller: Option<String>,
    pub(crate) new_guest_key: u8,
    pub(crate) expanded_mapping: Option<String>,
    origin: PlayerScreen,
    pub(crate) destination: Option<PlayerScreen>,
    pub(crate) saving: bool,
    ready: bool,
    pub(crate) error: Option<String>,
}

impl ConfigurationEdit {
    pub(crate) fn clear_destination(&mut self) {
        self.destination = None;
        self.transaction.clear_destination();
    }

    fn destination_view(&self) -> PlayerView {
        self.transaction.destination_view(self.destination)
    }

    pub(crate) fn gamepad_recording(&self) -> Option<&GamepadRecording> {
        self.recording
            .as_ref()
            .and_then(|recording| recording.controller.as_ref())
    }
}

impl EmulatorApp {
    pub(crate) fn begin_configuration_edit(&mut self) {
        self.player.editor = Some(ConfigurationEdit {
            catalog: self.player.catalog.clone(),
            baseline: self.player.catalog.clone(),
            transaction: self.begin_configuration_transaction(),
            recording: None,
            mapping_controller: None,
            new_guest_key: crate::host_keys::SCANCODE_ESCAPE,
            expanded_mapping: None,
            origin: self.player.screen,
            destination: None,
            saving: false,
            ready: false,
            error: None,
        });
    }

    pub(crate) fn guard_configuration_navigation(&mut self, screen: PlayerScreen) -> bool {
        let Some(editor) = &self.player.editor else {
            return false;
        };
        if editor.saving {
            return true;
        }
        if screen == PlayerScreen::Configuration {
            return false;
        }
        if editor.catalog != editor.baseline || editor.library_changed(&self.player) {
            if let Some(editor) = &mut self.player.editor {
                editor.destination = Some(screen);
            }
            return true;
        }
        false
    }

    pub fn cancel_configuration_edit(&mut self) {
        if self
            .player
            .editor
            .as_ref()
            .is_some_and(|editor| editor.saving)
        {
            return;
        }
        if let Some(editor) = self.player.editor.take() {
            self.player.screen = editor.origin;
            self.restore_configuration_view(editor.transaction.origin_view());
        }
    }

    pub(crate) fn discard_configuration_navigation(&mut self) {
        if let Some(editor) = self.player.editor.take() {
            self.finish_configuration_navigation(editor);
        }
    }

    fn finish_configuration_navigation(&mut self, mut editor: ConfigurationEdit) {
        let screen = editor.destination.unwrap_or(editor.origin);
        let mode = editor.destination_view();
        // A failed session-entry validation keeps a clean editor with its
        // original Cancel destination, rather than opening an editor from itself.
        editor.catalog = self.player.catalog.clone();
        editor.baseline = self.player.catalog.clone();
        self.reload_configuration_transaction(&mut editor.transaction);
        editor.recording = None;
        editor.clear_destination();
        editor.saving = false;
        editor.ready = false;
        editor.error = None;
        self.player.editor = Some(editor);
        self.enter_player_screen(screen, mode);
    }

    pub fn save_configuration_edit(&mut self) {
        let Some(editor) = &self.player.editor else {
            return;
        };
        if editor.saving {
            return;
        }
        if !self.precheck_configuration_save() {
            return;
        }
        let Some(editor) = &self.player.editor else {
            return;
        };
        let active = self.configuration_being_edited();
        let validation = (|| {
            editor.catalog.validate_all()?;
            if let Some(active) = self
                .player
                .active_configuration
                .as_ref()
                .filter(|_| self.player.is_active_library())
            {
                for mapping in &self.player.active_mappings {
                    if active.controls.uses_mapping(&mapping.id)
                        && editor.baseline.mapping(&mapping.id).is_some()
                        && editor.catalog.mapping(&mapping.id).is_none()
                    {
                        return Err(format!(
                            "{} is still used by the active session ({}).",
                            mapping.name, active.name
                        ));
                    }
                }
            }
            if let Some(configuration) = active {
                self.host_sources_available(&configuration.controls)?;
            }
            if self.host.status.running || !self.host.can_edit() {
                return Err("Wait for the current machine to pause before saving".into());
            }
            if self.host.error.is_some() || self.host.status.shutdown {
                return Err("The machine owner is unavailable".into());
            }
            Ok(())
        })();
        if let Err(error) = validation {
            self.configuration_error(error);
            return;
        }
        let ports = active
            .filter(|configuration| {
                self.player
                    .active_configuration
                    .as_ref()
                    .is_some_and(|active| active.controls != configuration.controls)
                    || self.player.active_mappings != editor.catalog.mappings
            })
            .map(|configuration| configuration.controls.ports.each_ref().map(|p| p.device));
        if !self.prepare_configuration_write() {
            return;
        }
        let Some(editor) = &mut self.player.editor else {
            return;
        };
        editor.error = None;
        editor.saving = true;
        if let Some(ports) = ports {
            self.host.queue_effect(
                HostCommand::ReconfigurePorts(ports),
                HostEffect::Configuration,
            );
        } else {
            editor.ready = true;
        }
    }

    pub(crate) fn complete_configuration_save(&mut self, result: Result<HostValue, String>) {
        if let Some(editor) = &mut self.player.editor {
            if editor.complete_configuration_rollback(&result) {
                return;
            }
            match result {
                Ok(_) => {
                    editor.ready = true;
                    editor.configuration_ports_applied();
                }
                Err(error) => {
                    editor.saving = false;
                    editor.error = Some(error);
                    editor.discard_configuration_write();
                }
            }
        }
    }

    pub(crate) fn poll_configuration_save(&mut self, ctx: &egui::Context) {
        if self.host.error.is_some() {
            if let Some(editor) = &mut self.player.editor {
                if editor.saving {
                    editor.saving = false;
                    editor.ready = false;
                    let error = editor.configuration_owner_unavailable();
                    editor.error = Some(error);
                }
            }
        }
        let Some(editor) = &self.player.editor else {
            return;
        };
        if !editor.ready {
            return;
        }
        let active = self
            .configuration_being_edited()
            .map(|configuration| configuration.controls.clone());
        if let (Some(controls), Some(runtime)) = (&active, &self.host.runtime) {
            if !runtime
                .input_sender()
                .configure(controls, &editor.catalog.mappings)
            {
                ctx.request_repaint_after(crate::host_runtime::HOST_RETRY_DELAY);
                return;
            }
        }
        let Some(editor) = self.player.editor.take() else {
            return;
        };
        let Some(editor) = self.publish_configuration_write(editor) else {
            return;
        };
        if let (Some(controls), Some(active)) = (active, &mut self.player.active_configuration) {
            active.controls = controls;
            self.player
                .active_mappings
                .clone_from(&editor.catalog.mappings);
        }
        self.player.settings_dirty |= editor.catalog != self.player.catalog;
        #[cfg(target_arch = "wasm32")]
        {
            let current_boot_choice = self
                .player
                .catalog
                .selected()
                .map(|profile| (&profile.id, &profile.launch.rom));
            let saved_boot_choice = editor
                .catalog
                .selected()
                .map(|profile| (&profile.id, &profile.launch.rom));
            if current_boot_choice != saved_boot_choice {
                self.player.manual_setup.kickstart = None;
            }
        }
        self.player.catalog = editor.catalog.clone();
        self.file_error = None;
        self.finish_configuration_navigation(editor);
    }

    fn configuration_being_edited(&self) -> Option<&crate::player_config::NamedConfiguration> {
        if !self.player.is_active_library() {
            return None;
        }
        let active = self.player.active_configuration.as_ref()?;
        let editor = self.player.editor.as_ref()?;
        let baseline = editor
            .baseline
            .configurations
            .iter()
            .find(|cfg| cfg.id == active.id)?;
        let configuration = editor
            .catalog
            .configurations
            .iter()
            .find(|cfg| cfg.id == active.id)?;
        let matches_session = baseline.controls == active.controls
            && editor.baseline.mappings == self.player.active_mappings;
        let changed_controls = configuration.controls != baseline.controls
            || editor.catalog.mappings != editor.baseline.mappings;
        (matches_session || changed_controls).then_some(configuration)
    }

    pub(crate) fn configuration_error(&mut self, error: String) {
        if let Some(editor) = &mut self.player.editor {
            editor.error = Some(error);
        }
    }
}

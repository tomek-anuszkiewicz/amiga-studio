//! GUI-owned command bookkeeping; the machine is moved once at first update.

use crate::host_commands::{HostCommand, HostReply, HostStatus, StorageFailure, StorageFailures};
#[cfg(not(target_arch = "wasm32"))]
use crate::host_commands::{StudioCommand, ViewMode};
use crate::host_input::KeyboardEvent;
#[cfg(not(target_arch = "wasm32"))]
use crate::host_inspection::HostInspection;
use crate::host_owner::MachineOwner;
use crate::host_runtime::{HostInputSender, HostRuntime, HostRuntimeError, HOST_RETRY_DELAY};
use crate::input_mapping::GamepadRecording;
use crate::player::{PlayerEffect, PlayerState};
use std::collections::{HashMap, VecDeque};

#[cfg_attr(target_arch = "wasm32", path = "app_host/browser/platform.rs")]
#[cfg_attr(not(target_arch = "wasm32"), path = "app_host/native/platform.rs")]
mod platform;
#[cfg(not(target_arch = "wasm32"))]
mod studio;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/test_app_host_disk_mount.rs"]
mod test_app_host_disk_mount;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/test_app_host_storage.rs"]
mod test_app_host_storage;

#[derive(Debug)]
pub(crate) enum HostEffect {
    Clock,
    Run,
    Pause,
    Command,
    #[cfg(not(target_arch = "wasm32"))]
    Inspection,
    Player(PlayerEffect),
    Configuration,
    #[cfg(feature = "fps-benchmark")]
    GameFpsReply,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default)]
enum FloppyLog {
    #[default]
    Disabled,
    PerUser(Option<std::path::PathBuf>),
}

#[derive(Debug)]
pub struct AppHost {
    pub(crate) keyboard_pending: VecDeque<(KeyboardEvent, u64)>,
    capture_requested: bool,
    #[cfg(not(target_arch = "wasm32"))]
    native_input: platform::NativeInput,
    pub status: HostStatus,
    #[cfg(not(target_arch = "wasm32"))]
    pub data: Option<Box<HostInspection>>,
    pub presented: Option<crate::host_video::FrameInfo>,
    pub runtime: Option<HostRuntime>,
    #[cfg(not(target_arch = "wasm32"))]
    floppy_log: FloppyLog,
    startup: Option<MachineOwner>,
    queued: VecDeque<(HostCommand, HostEffect)>,
    pending: HashMap<u64, HostEffect>,
    #[cfg(not(target_arch = "wasm32"))]
    inspection: studio::InspectionRequests,
    activation_pending: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) inspector_revision: Option<u64>,
    pub(crate) commands: Vec<HostCommand>,
    pub(crate) error: Option<HostRuntimeError>,
    pub(crate) storage_reports: StorageFailures,
    pub(crate) storage_panel_open: bool,
    storage_modal_seen: bool,
}

impl AppHost {
    fn fail(&mut self, error: HostRuntimeError) {
        self.error.get_or_insert(error);
        self.queued.clear();
        self.pending.clear();
        self.commands.clear();
        self.activation_pending = false;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.inspection.requested = false;
            self.native_input.release_generation = None;
        }
        self.status.running = false;
        self.status.continuous_run = false;
        self.status.pause_pending = false;
    }

    pub(crate) fn accept_status(&mut self, status: HostStatus) {
        if status.generation != self.status.generation {
            self.presented = None;
            self.keyboard_pending.clear();
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.accept_native_status(status);
        self.status = status;
    }

    pub(crate) fn new(owner: MachineOwner) -> Self {
        Self {
            keyboard_pending: VecDeque::new(),
            capture_requested: false,
            #[cfg(not(target_arch = "wasm32"))]
            native_input: Default::default(),
            status: owner.status(),
            #[cfg(not(target_arch = "wasm32"))]
            data: None,
            presented: None,
            runtime: None,
            #[cfg(not(target_arch = "wasm32"))]
            floppy_log: FloppyLog::default(),
            startup: Some(owner),
            queued: VecDeque::new(),
            pending: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            inspection: Default::default(),
            activation_pending: false,
            #[cfg(not(target_arch = "wasm32"))]
            inspector_revision: None,
            commands: Vec::new(),
            error: None,
            storage_reports: Default::default(),
            storage_panel_open: false,
            storage_modal_seen: false,
        }
    }

    fn accept_storage_failure(&mut self, failure: StorageFailure) {
        if failure.space_exhausted {
            if self.storage_modal_seen {
                return;
            }
            self.storage_modal_seen = true;
        } else {
            self.storage_panel_open = true;
        }
        self.storage_reports.push(failure);
    }

    pub(crate) fn storage_exhausted(&self) -> bool {
        self.storage_modal_seen || self.status.storage_exhausted
    }

    pub fn queue(&mut self, command: HostCommand) {
        let effect = match &command {
            HostCommand::SupplyUtc(_) => HostEffect::Clock,
            HostCommand::Run => HostEffect::Run,
            HostCommand::Pause | HostCommand::PauseForNavigation => HostEffect::Pause,
            _ => HostEffect::Command,
        };
        self.queue_effect(command, effect);
    }

    pub fn is_idle(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if !self.native_input.pending.is_empty() || self.native_input.release_generation.is_some() {
            return false;
        }
        self.queued.is_empty()
            && self.pending.is_empty()
            && self.commands.is_empty()
            && self.keyboard_pending.is_empty()
            && !self.status.pause_pending
            && !self.activation_pending
            && !self.switch_pending()
    }

    pub(crate) fn can_edit(&self) -> bool {
        if self.switch_pending() {
            return false;
        }
        self.error.is_none()
            && self
                .queued
                .iter()
                .all(|(_, effect)| matches!(effect, HostEffect::Clock))
            && self
                .pending
                .values()
                .all(|effect| matches!(effect, HostEffect::Clock))
            && self.commands.is_empty()
    }

    #[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
    pub(crate) fn library_autosave_is_only_player_operation(&self) -> bool {
        let mut operations = self
            .queued
            .iter()
            .map(|(_, effect)| effect)
            .chain(self.pending.values())
            .filter_map(|effect| match effect {
                HostEffect::Player(operation) => Some(operation),
                _ => None,
            });
        matches!(
            operations.next(),
            Some(PlayerEffect::LibraryProgress {
                kind: crate::game_library::SaveKind::Autosave,
                ..
            })
        ) && operations.next().is_none()
    }

    pub(crate) fn pause_requested(&self) -> bool {
        self.status.pause_pending
            || self
                .queued
                .iter()
                .any(|(_, effect)| matches!(effect, HostEffect::Pause))
            || self
                .pending
                .values()
                .any(|effect| matches!(effect, HostEffect::Pause))
    }

    pub(crate) fn refresh_utc(&mut self, utc: i64) {
        let clock_pending = self
            .queued
            .iter()
            .any(|(_, effect)| matches!(effect, HostEffect::Clock))
            || self
                .pending
                .values()
                .any(|effect| matches!(effect, HostEffect::Clock));
        if !clock_pending
            && self.status.rtc_time != utc.wrapping_add(self.status.battery.offset_seconds)
            && !self.status.shutdown
        {
            self.queue(HostCommand::SupplyUtc(utc));
        }
    }

    pub(crate) fn queue_effect(&mut self, command: HostCommand, effect: HostEffect) {
        if self.error.is_some() {
            return;
        }
        self.queued.push_back((command, effect));
    }

    pub(crate) fn flush(&mut self) {
        for command in std::mem::take(&mut self.commands) {
            self.queue(command);
        }
        if self.error.is_some() || self.status.shutdown {
            return;
        }
        let Some(runtime) = &mut self.runtime else {
            return;
        };
        while let Some((command, effect)) = self.queued.pop_front() {
            #[cfg(not(target_arch = "wasm32"))]
            let (command, effect) = {
                let run = matches!(&command, HostCommand::Run);
                let launch = matches!(&effect, HostEffect::Player(PlayerEffect::Launch { .. }));
                // Let an earlier handoff finish before starting or replacing its machine.
                if (run || launch) && (runtime.view_pending() || self.status.switch_pending) {
                    self.queued.push_front((command, effect));
                    break;
                }
                if run && self.status.view == ViewMode::Developer && !self.inspection.requested {
                    self.queued.push_front((command, effect));
                    self.inspection.requested = true;
                    (
                        HostCommand::Studio(StudioCommand::Inspect),
                        HostEffect::Inspection,
                    )
                } else {
                    (command, effect)
                }
            };
            match runtime.submit(command) {
                Ok(id) => {
                    self.pending.insert(id, effect);
                }
                Err(busy) => {
                    self.queued.push_front((busy.0, effect));
                    break;
                }
            }
        }
    }

    pub(crate) fn request_submission_retry(&self, context: &egui::Context) {
        if !self.queued.is_empty() && self.error.is_none() {
            context.request_repaint_after(HOST_RETRY_DELAY);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn enable_floppy_log(&mut self, directory: Option<std::path::PathBuf>) {
        self.floppy_log = FloppyLog::PerUser(directory);
    }

    fn start_runtime(&mut self, context: &egui::Context) -> Result<bool, ()> {
        if self.error.is_some() {
            return Err(());
        }
        let Some(owner) = self.startup.take() else {
            return Ok(false);
        };
        #[cfg(not(target_arch = "wasm32"))]
        let runtime = match std::mem::take(&mut self.floppy_log) {
            FloppyLog::Disabled => HostRuntime::start(owner, context.clone()),
            FloppyLog::PerUser(directory) => {
                HostRuntime::start_with_floppy_log(owner, context.clone(), directory)
            }
        };
        #[cfg(target_arch = "wasm32")]
        let runtime = HostRuntime::start(owner, context.clone());
        match runtime {
            Ok(runtime) => {
                self.runtime = Some(runtime);
                Ok(true)
            }
            Err(error) => {
                self.fail(error);
                Err(())
            }
        }
    }

    fn collect_replies(&mut self, mut complete: impl FnMut(&mut Self, HostEffect, HostReply)) {
        if let Some(runtime) = &mut self.runtime {
            match runtime.poll() {
                Ok(replies) => {
                    let status = runtime.status();
                    let failures = runtime.take_storage_failures();
                    self.accept_status(status);
                    for failure in failures.reports.into_iter().chain(failures.exhausted) {
                        self.accept_storage_failure(failure);
                    }
                    for reply in replies {
                        if let Some(effect) = self.pending.remove(&reply.id) {
                            complete(self, effect, reply);
                        }
                    }
                }
                Err(error) => self.fail(error),
            }
        }
    }
}

impl crate::EmulatorApp {
    pub(crate) fn record_storage_failure(&mut self, failure: StorageFailure) {
        if failure.space_exhausted && !self.host.storage_exhausted() {
            self.player.captured = false;
            self.host.queue(HostCommand::SuspendForStorage);
        }
        self.host.accept_storage_failure(failure);
    }

    pub(crate) fn poll_host(&mut self, ctx: &egui::Context, first_pass: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_close_request(ctx);
        let previous = self.host.status;
        let completed = self.poll_machine(ctx);
        for (effect, reply) in completed {
            #[cfg(feature = "fps-benchmark")]
            if let Some(run) = &mut self.game_fps {
                run.observe_owner_reply(reply.status);
            }
            match effect {
                HostEffect::Player(action) => self.complete_player(action, reply.value, ctx),
                HostEffect::Configuration => self.complete_configuration_save(reply.value),
                #[cfg(feature = "fps-benchmark")]
                HostEffect::GameFpsReply => {
                    if let Some(run) = &mut self.game_fps {
                        run.accept_reply(reply);
                    }
                }
                HostEffect::Command | HostEffect::Run | HostEffect::Pause => {
                    if let Err(error) = reply.value {
                        self.file_error = Some(error);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                HostEffect::Inspection => {}
                HostEffect::Clock => {}
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_close_completion(ctx);
        if previous.generation != self.host.status.generation || self.host.storage_exhausted() {
            self.player.captured = false;
        }
        for (drive, status) in self.host.status.drives.iter().enumerate() {
            if !status.inserted {
                self.player.mounted[drive] = None;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.update_studio_status(previous);
        if let Some(error) = &self.host.error {
            self.file_error = Some(match error {
                HostRuntimeError::Fatal(message) => message.clone(),
                error => format!("Machine worker failed: {error:?}"),
            });
        }
        if first_pass {
            self.host.refresh_utc(crate::host_clock::utc_now());
        }
    }
}

impl crate::EmulatorApp {
    pub(crate) fn finish_ui_pass(
        &mut self,
        ctx: &egui::Context,
        first_pass: bool,
        capture_requested: bool,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        crate::window_keyboard::with_artwork_paste(ctx, |paste| {
            paste.active = self.player.screen == crate::player::PlayerScreen::Library
                && self.player.native.library_editor.is_some()
                && !self.editing_start_state_name()
                && !self.editing_save_description()
                && self.file_error.is_none();
            if !paste.active {
                paste.pending = None;
            }
        });

        self.host.capture_requested |= capture_requested;
        if first_pass {
            let capture_requested = std::mem::take(&mut self.host.capture_requested);
            self.update_host_input(ctx, capture_requested);
        }
        self.host.flush();
        self.host.request_submission_retry(ctx);
    }

    pub(crate) fn poll_window_actions(&mut self, ctx: &egui::Context, first_pass: bool) {
        if first_pass {
            #[cfg(not(target_arch = "wasm32"))]
            self.poll_file_dialog(ctx);
            self.handle_gamepad_actions(ctx);
        }
    }

    fn handle_gamepad_actions(&mut self, ctx: &egui::Context) {
        if self.keyboard_policy(ctx).frontend_active() {
            if let Some(runtime) = &self.host.runtime {
                for action in runtime.input_sender().take_frontend_actions() {
                    use crate::player_config::FrontendAction;
                    #[cfg(not(target_arch = "wasm32"))]
                    if action == FrontendAction::Debug {
                        self.set_view_mode(crate::ViewMode::Developer);
                        continue;
                    }
                    if let Some(command) = action.key_command() {
                        self.apply_key_command(command, ctx);
                    }
                    if action == FrontendAction::Load {
                        break;
                    }
                }
            }
        }
    }

    fn update_host_input(&mut self, ctx: &egui::Context, capture_requested: bool) {
        let mut policy = self.keyboard_policy(ctx);
        let capture = policy.gameplay_active() && (self.player.captured || capture_requested);
        self.player.captured = self.host.resolve_pointer_capture(ctx, capture);
        if self.player.captured {
            if let Some(error) =
                self.player
                    .active_configuration
                    .as_ref()
                    .and_then(|configuration| {
                        configuration.validate(self.player.current_mappings()).err()
                    })
            {
                self.player.captured = false;
                self.file_error = Some(format!(
                    "Correct input configuration before capture: {error}"
                ));
                policy.gui_owns_input = true;
            }
        }
        policy.native_mouse_captured = platform::NATIVE_POINTER_CAPTURE && self.player.captured;
        let gameplay = policy.gameplay_active();
        if !gameplay {
            self.host
                .keyboard_pending
                .retain(|(event, _)| *event == KeyboardEvent::ReleaseAll);
        }
        let frontend = policy.frontend_active();
        crate::keyboard_input::with_inbox(ctx, |inbox| {
            inbox.set_policy(policy, self.host.status.generation);
            if !self.player.editor.as_ref().is_some_and(|editor| {
                editor
                    .recording
                    .as_ref()
                    .is_some_and(|recording| recording.controller.is_none())
            }) {
                inbox.stop_recording();
            }
        });

        if self.host.error.is_none() {
            self.publish_host_input(ctx, gameplay, frontend);
        }
    }
}

fn middle_button_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|input| input.pointer.button_pressed(egui::PointerButton::Middle))
}

fn activate_host_input(
    ctx: &egui::Context,
    player: &mut PlayerState,
    sender: &HostInputSender,
    pending: &mut bool,
    apply: impl FnOnce(Option<&GamepadRecording>) -> bool,
) -> bool {
    let configured = player
        .active_configuration
        .as_ref()
        .is_none_or(|configuration| {
            sender.configure(&configuration.controls, player.current_mappings())
        });
    if let Some(pads) = sender.gamepads() {
        player.gamepads = pads;
    }
    let activated = configured
        && apply(
            player
                .editor
                .as_ref()
                .and_then(|editor| editor.gamepad_recording()),
        );
    *pending = !activated;
    if *pending {
        ctx.request_repaint_after(HOST_RETRY_DELAY);
    }
    activated
}

fn publish_pending_keys(
    ctx: &egui::Context,
    pending: &mut VecDeque<(KeyboardEvent, u64)>,
    mut send: impl FnMut(&KeyboardEvent, u64) -> bool,
) {
    while let Some((event, generation)) = pending.front() {
        if !send(event, *generation) {
            ctx.request_repaint_after(HOST_RETRY_DELAY);
            break;
        }
        pending.pop_front();
    }
}

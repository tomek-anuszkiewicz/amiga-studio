//! GUI-owned command bookkeeping and accepted machine state.

use crate::host_input::KeyboardEvent;
use crate::host_runtime::{HostInputSender, HostRuntimeError, HOST_RETRY_DELAY};
use crate::input_mapping::GamepadRecording;
use crate::player::{PlayerEffect, PlayerState};
use crate::video_frame::{VideoFrame, VideoImages};
use exchange::commands::{
    FrontendEvent, HostCommand, HostReply, HostStatus, StorageFailure, StorageFailures,
};
#[cfg(not(target_arch = "wasm32"))]
use exchange::inspection::HostInspection;
use exchange::{Frontend, Lifecycle, Startup, Wake};
use std::collections::{HashMap, VecDeque};

mod commands;
mod picture;
#[cfg_attr(target_arch = "wasm32", path = "browser/platform.rs")]
#[cfg_attr(not(target_arch = "wasm32"), path = "native/platform.rs")]
mod platform;
#[cfg(not(target_arch = "wasm32"))]
mod studio;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_app_host_disk_mount.rs"]
mod test_app_host_disk_mount;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_app_host_storage.rs"]
mod test_app_host_storage;

#[derive(Debug)]
pub(crate) enum HostEffect {
    Clock,
    Run,
    Pause,
    PauseSubmittedEarly,
    EarlyPause,
    Command,
    Picture,
    #[cfg(not(target_arch = "wasm32"))]
    Inspection,
    Player(PlayerEffect),
    Configuration,
    #[cfg(target_arch = "wasm32")]
    PackagePreview(String),
    #[cfg(feature = "fps-benchmark")]
    GameFpsReply,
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
    pub presented: Option<crate::video::FrameInfo>,
    pub runtime: Option<Lifecycle>,
    pub frontend: Option<Frontend>,
    startup: Option<Startup>,
    pub(crate) disk_host: crate::disk_storage::GuiDiskHost,
    utc_now: fn() -> i64,
    accepted_initial_status: bool,
    #[cfg(not(target_arch = "wasm32"))]
    shutdown_received: bool,
    next_request: u64,
    generation_barrier: Option<u64>,
    #[cfg(not(target_arch = "wasm32"))]
    view_barrier: Option<(u64, u64)>,
    queued: VecDeque<(HostCommand, HostEffect)>,
    pending: HashMap<u64, PendingCommand>,
    picture: picture::Pictures,
    latest_video: Option<VideoFrame>,
    video_images: VideoImages,
    #[cfg(not(target_arch = "wasm32"))]
    inspection: studio::InspectionRequests,
    activation_pending: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) inspector_revision: Option<u64>,
    pub(crate) commands: Vec<HostCommand>,
    pub(crate) error: Option<HostRuntimeError>,
    pub(crate) storage_reports: StorageFailures,
    pub(crate) storage_panel_open: bool,
    pub(crate) disk_clock_warnings: VecDeque<String>,
}

#[derive(Debug)]
struct PendingCommand {
    effect: HostEffect,
    restores_picture: bool,
    refreshes_stopped_picture: bool,
    retries_interrupted_picture: bool,
}

impl AppHost {
    pub(crate) fn load_startup_battery(&mut self, battery: exchange::rtc_battery::RtcBattery) {
        if let Some(startup) = &mut self.startup {
            startup.battery = battery;
            self.status = startup.initial_status();
        }
    }

    fn fail(&mut self, error: HostRuntimeError) {
        self.error.get_or_insert(error);
        self.queued.clear();
        self.pending.clear();
        self.commands.clear();
        self.activation_pending = false;
        self.generation_barrier = None;
        self.picture = Default::default();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.view_barrier = None;
            self.status.switch_pending = false;
            self.inspection.requested = false;
            self.native_input.release_generation = None;
        }
        self.status.running = false;
        self.status.continuous_run = false;
        self.status.pause_pending = false;
    }

    fn accept_status(&mut self, status: HostStatus) {
        if self.accepted_initial_status
            && ((status.revision, status.publication)
                < (self.status.revision, self.status.publication)
                || status.generation < self.status.generation
                || (self.generation_barrier.is_some()
                    && status.generation != self.status.generation))
        {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.accepted_initial_status && status.view_epoch < self.status.view_epoch {
            return;
        }
        self.picture
            .accept_status(self.status, status, !self.accepted_initial_status);
        self.accepted_initial_status = true;
        if status.generation != self.status.generation {
            self.presented = None;
            self.keyboard_pending.clear();
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.accept_native_status(status);
        self.status = status;
    }

    pub(crate) fn new(startup: Startup, utc_now: fn() -> i64) -> Self {
        Self {
            keyboard_pending: VecDeque::new(),
            capture_requested: false,
            #[cfg(not(target_arch = "wasm32"))]
            native_input: Default::default(),
            status: startup.initial_status(),
            #[cfg(not(target_arch = "wasm32"))]
            data: None,
            presented: None,
            runtime: None,
            frontend: None,
            startup: Some(startup),
            disk_host: Default::default(),
            utc_now,
            accepted_initial_status: false,
            #[cfg(not(target_arch = "wasm32"))]
            shutdown_received: false,
            next_request: 1,
            generation_barrier: None,
            #[cfg(not(target_arch = "wasm32"))]
            view_barrier: None,
            queued: VecDeque::new(),
            pending: HashMap::new(),
            picture: Default::default(),
            latest_video: None,
            video_images: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            inspection: Default::default(),
            activation_pending: false,
            #[cfg(not(target_arch = "wasm32"))]
            inspector_revision: None,
            commands: Vec::new(),
            error: None,
            storage_reports: Default::default(),
            storage_panel_open: false,
            disk_clock_warnings: VecDeque::new(),
        }
    }

    fn accept_disk_clock_warning(&mut self, drive: usize, message: String) {
        let warning = format!("DF{drive}: {message}");
        #[cfg(not(target_arch = "wasm32"))]
        eprintln!("{warning}");
        #[cfg(target_arch = "wasm32")]
        platform::report_disk_clock_warning(&warning);
        self.disk_clock_warnings.push_back(warning);
    }

    fn accept_storage_failure(&mut self, failure: StorageFailure) {
        self.storage_panel_open = true;
        #[cfg(target_arch = "wasm32")]
        platform::report_floppy_failure(&failure);
        self.storage_reports.push(failure);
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

    #[cfg(all(not(target_arch = "wasm32"), feature = "fps-benchmark"))]
    pub(crate) fn has_owner_status(&self) -> bool {
        self.accepted_initial_status
    }

    pub fn is_idle(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if !self.native_input.pending.is_empty() || self.native_input.release_generation.is_some() {
            return false;
        }
        (self.accepted_initial_status || self.error.is_some())
            && self.picture.is_idle()
            && self.queued.is_empty()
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
                .all(|(_, effect)| matches!(effect, HostEffect::Clock | HostEffect::Picture))
            && self
                .pending
                .values()
                .all(|pending| matches!(pending.effect, HostEffect::Clock | HostEffect::Picture))
            && self.commands.is_empty()
    }

    #[cfg(all(feature = "fps-benchmark", not(target_arch = "wasm32")))]
    pub(crate) fn library_autosave_is_only_player_operation(&self) -> bool {
        let mut operations = self
            .queued
            .iter()
            .map(|(_, effect)| effect)
            .chain(self.pending.values().map(|pending| &pending.effect))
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
            || self.queued.iter().any(|(_, effect)| {
                matches!(effect, HostEffect::Pause | HostEffect::PauseSubmittedEarly)
            })
            || self.pending.values().any(|pending| {
                matches!(
                    pending.effect,
                    HostEffect::Pause | HostEffect::PauseSubmittedEarly
                )
            })
    }

    pub(crate) fn refresh_utc(&mut self, utc: i64) {
        let clock_pending = !self.accepted_initial_status
            || self
                .queued
                .iter()
                .any(|(_, effect)| matches!(effect, HostEffect::Clock))
            || self
                .pending
                .values()
                .any(|pending| matches!(pending.effect, HostEffect::Clock));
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

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn enable_floppy_log(&mut self, directory: Option<std::path::PathBuf>) {
        if let Some(startup) = &mut self.startup {
            startup.floppy_log_directory = Some(directory);
        }
    }

    fn start_runtime(&mut self, context: &egui::Context) -> Result<bool, ()> {
        if self.error.is_some() {
            return Err(());
        }
        let Some(startup) = self.startup.take() else {
            return Ok(false);
        };
        let ctx = context.clone();
        let wake = Wake::new(move |delay| {
            if delay.is_zero() {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(delay);
            }
        });
        #[cfg(target_arch = "wasm32")]
        let wake = platform::connect_keyboard(wake, context);
        let (frontend, worker) = exchange::queues(wake);
        match exchange::host_runtime::start_with_media(worker, startup, self.disk_host.clone()) {
            Ok(runtime) => {
                self.frontend = Some(frontend);
                self.runtime = Some(runtime);
                Ok(true)
            }
            Err(error) => {
                self.fail(error);
                Err(())
            }
        }
    }

    fn collect_replies(
        &mut self,
        ctx: &egui::Context,
        mut complete: impl FnMut(&mut Self, HostEffect, HostReply),
    ) {
        if self.picture.restored_frame.is_some() {
            return;
        }
        loop {
            let event = if let Some(reply) = self.picture.restore_reply.take() {
                Ok(Some(FrontendEvent::Reply(reply)))
            } else if let Some(frontend) = &mut self.frontend {
                frontend.events.try_recv()
            } else {
                break;
            };
            match event {
                Ok(Some(FrontendEvent::Reply(reply))) => {
                    let success = reply.value.as_ref().is_ok_and(|value| {
                        !matches!(
                            value,
                            crate::host_commands::HostValue::MediaPreparationCanceled
                        )
                    });
                    let restored = success
                        && self
                            .pending
                            .get(&reply.id)
                            .is_some_and(|pending| pending.restores_picture);
                    if restored {
                        match self.take_restored_picture(&reply) {
                            Ok(Some(frame)) => self.picture.restored_frame = Some(frame),
                            Ok(None) => {
                                // Keep the accepted timeline unchanged until the exact image is ready to draw.
                                self.picture.restore_reply = Some(reply);
                                break;
                            }
                            Err(error) => {
                                self.fail(HostRuntimeError::Fatal(format!(
                                    "Could not read restored machine image: {error}"
                                )));
                                break;
                            }
                        }
                    }
                    if self.generation_barrier == Some(reply.id) {
                        self.generation_barrier = None;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if self.view_barrier.is_some_and(|(id, _)| id == reply.id)
                        && !reply.status.switch_pending
                    {
                        self.view_barrier = None;
                    }
                    self.accept_status(reply.status);
                    let Some(pending) = self.pending.remove(&reply.id) else {
                        continue;
                    };
                    if restored {
                        self.picture.invalidate_stop();
                    } else if pending.refreshes_stopped_picture && success && !self.status.running {
                        self.picture.refresh_stop();
                    } else if matches!(pending.effect, HostEffect::Picture) && reply.value.is_err()
                    {
                        self.picture.reject_request(reply.id);
                    } else if pending.retries_interrupted_picture
                        && reply.value.is_err()
                        && !self.status.running
                    {
                        self.picture.refresh_stop();
                    }
                    complete(self, pending.effect, reply);
                    if restored {
                        // Present the restored raster before accepting later execution events.
                        ctx.request_repaint();
                        break;
                    }
                }
                Ok(Some(FrontendEvent::StatusChanged(status))) => {
                    self.accept_status(status);
                    #[cfg(not(target_arch = "wasm32"))]
                    if self.view_barrier.is_some_and(|(_, epoch)| {
                        self.status.view_epoch != epoch && !self.status.switch_pending
                    }) {
                        self.view_barrier = None;
                    }
                }
                Ok(Some(FrontendEvent::Shutdown(status))) => {
                    self.accept_status(status);
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        self.shutdown_received = true;
                    }
                }
                Ok(Some(FrontendEvent::MediaClockWarning { drive, message })) => {
                    self.accept_disk_clock_warning(drive, message);
                }
                Ok(Some(FrontendEvent::StorageFailure(failure))) => {
                    self.accept_storage_failure(failure)
                }
                Ok(Some(_)) => continue,
                Ok(None) => break,
                Err(error) => {
                    self.fail(error);
                    break;
                }
            }
        }
        if let Some(error) = self.runtime.as_ref().and_then(Lifecycle::error) {
            self.fail(error);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn view_pending(&self) -> bool {
        self.view_barrier.is_some()
    }
}

impl crate::EmulatorApp {
    fn flush_host_commands(&mut self) {
        self.host.flush(
            #[cfg(all(target_arch = "wasm32", feature = "fps-benchmark"))]
            self.game_fps.as_deref_mut(),
        );
    }

    pub(crate) fn record_storage_failure(&mut self, failure: StorageFailure) {
        self.host.accept_storage_failure(failure);
    }

    /// Services the machine's events and queues follow-up commands without laying out a frame.
    pub fn poll_host(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.poll_close_request(ctx);
            self.poll_library_load(ctx);
        }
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
                #[cfg(target_arch = "wasm32")]
                HostEffect::PackagePreview(id) => self.complete_start_preview(id, reply.value),
                #[cfg(feature = "fps-benchmark")]
                HostEffect::GameFpsReply => {
                    if let Some(run) = &mut self.game_fps {
                        run.accept_reply(reply);
                    }
                }
                HostEffect::Command
                | HostEffect::Run
                | HostEffect::Pause
                | HostEffect::PauseSubmittedEarly => {
                    if let Err(error) = reply.value {
                        self.file_error = Some(error);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                HostEffect::Inspection => {}
                HostEffect::Clock | HostEffect::Picture | HostEffect::EarlyPause => {}
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_close_completion(ctx);
        if previous.generation != self.host.status.generation {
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
        self.host.refresh_utc((self.host.utc_now)());
        self.host.request_stopped_picture();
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
                && self.file_error.is_none()
                && self.host.disk_clock_warnings.is_empty();
            if !paste.active {
                paste.pending = None;
            }
        });

        self.host.capture_requested |= capture_requested;
        if first_pass {
            let capture_requested = std::mem::take(&mut self.host.capture_requested);
            self.update_host_input(ctx, capture_requested);
        }
        self.flush_host_commands();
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
            if let Some(frontend) = &self.host.frontend {
                for action in frontend.input.take_frontend_actions() {
                    use crate::player_config::FrontendAction;
                    #[cfg(not(target_arch = "wasm32"))]
                    if action == FrontendAction::Debug {
                        self.set_view_mode(crate::ViewMode::Developer);
                        continue;
                    }
                    if let Some(command) = crate::keyboard_input::frontend_key_command(action) {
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
        #[cfg(feature = "fps-benchmark")]
        let capture = capture && self.game_fps.is_none();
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

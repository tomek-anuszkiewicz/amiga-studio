//! Opt-in Game launch and emulated field measurement.

#[cfg(target_arch = "wasm32")]
pub(crate) mod browser;
#[path = "../../floppy_fps"]
mod floppy {
    pub(super) mod window;
}
mod focus;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
mod native_library;
#[cfg(not(target_arch = "wasm32"))]
pub use native::NativeStartup;
#[path = "../../mixed_load_fps"]
mod mixed_load_fps {
    pub(super) mod window;
}
mod progress;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "tests/test_native_interruption.rs"]
mod test_native_interruption;

use floppy::window as floppy_window;
pub use floppy_window::stopped_floppy_flushed;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use focus::native::observe_native_event;

use crate::player::PlayerScreen;
use crate::runtime::HostEffect;
use crate::EmulatorApp;
#[cfg(not(target_arch = "wasm32"))]
use exchange::commands::ViewMode;
use exchange::commands::{HostCommand, HostObservation, HostReply, HostStatus, HostValue};
#[cfg(target_arch = "wasm32")]
use exchange::fps::validate_writable_df0;
use exchange::fps::{validate_floppy_playback, FpsCommand, FpsObservation, FpsValue, PeakWorkload};
#[cfg(not(target_arch = "wasm32"))]
use focus::native as native_focus;
use mixed_load_fps::window::{Boot, Progress, Sample, Sampler};
#[cfg(not(target_arch = "wasm32"))]
use native_library::Media;
#[cfg(not(target_arch = "wasm32"))]
use progress::StartupFocus;
use progress::{
    validate_running, validate_session, validate_speed, Display, SpeedChange, BOOT_SPEED,
    DOUBLE_SPEED, MEASUREMENT_SPEED,
};
use std::time::Duration;

#[derive(Debug)]
enum Stage {
    #[cfg(not(target_arch = "wasm32"))]
    WaitingForFocus,
    #[cfg(not(target_arch = "wasm32"))]
    Launching(u64),
    #[cfg(target_arch = "wasm32")]
    BrowserPackage {
        previous: Option<u64>,
        input: browser::RunInput,
    },
    #[cfg(target_arch = "wasm32")]
    BrowserWaitingForFocus,
    Boot(Boot),
    SettingSpeed(SpeedChange),
    Sampling(Sampler),
    Floppy,
    Pausing {
        early_boot: Option<Progress>,
    },
    ReadingAfter {
        early_boot: Option<Progress>,
    },
    Finished,
}

impl Stage {
    fn waiting_for_foreground(&self) -> bool {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::WaitingForFocus => true,
            #[cfg(target_arch = "wasm32")]
            Self::BrowserPackage { .. } | Self::BrowserWaitingForFocus => true,
            _ => false,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn observed_phase(&self) -> Option<native_focus::Phase> {
        match self {
            Self::Launching(_) | Self::Boot(_) | Self::SettingSpeed(_) => {
                Some(native_focus::Phase::GuestStartup)
            }
            Self::Sampling(sampler) => Some(sampler.phase()),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct GameFps {
    #[cfg(not(target_arch = "wasm32"))]
    result_path: std::path::PathBuf,
    #[cfg(target_arch = "wasm32")]
    browser_focus: browser::Focus,
    #[cfg(target_arch = "wasm32")]
    browser_boot: Option<browser::PackageBoot>,
    #[cfg(target_arch = "wasm32")]
    autosave_during_timing: bool,
    #[cfg(target_arch = "wasm32")]
    autosave_committed: bool,
    #[cfg(not(target_arch = "wasm32"))]
    startup_focus: StartupFocus,
    #[cfg(not(target_arch = "wasm32"))]
    interruption: Option<native_focus::Interruption>,
    #[cfg(not(target_arch = "wasm32"))]
    clock: std::time::Instant,
    renderer: String,
    stage: Stage,
    floppy: Option<floppy_window::Run>,
    #[cfg(not(target_arch = "wasm32"))]
    media: Option<Media>,
    generation: Option<u64>,
    reply_pending: bool,
    boot: Option<(Progress, Progress)>,
    after: Option<Progress>,
    sample: Option<Sample>,
    peak: bool,
    peak_started: bool,
    field_boundaries_ns: Option<Vec<(u64, u64)>>,
    display: Option<Display>,
    error: Option<String>,
}

impl GameFps {
    fn new(
        #[cfg(not(target_arch = "wasm32"))] media: Result<Option<Media>, String>,
        renderer: String,
        #[cfg(not(target_arch = "wasm32"))] result_path: std::path::PathBuf,
        #[cfg(target_arch = "wasm32")] browser_focus: browser::Focus,
    ) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let (media, error) = match media {
            Ok(media) => (media, None),
            Err(error) => (None, Some(error)),
        };
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            result_path,
            #[cfg(target_arch = "wasm32")]
            browser_focus,
            #[cfg(target_arch = "wasm32")]
            browser_boot: None,
            #[cfg(target_arch = "wasm32")]
            autosave_during_timing: false,
            #[cfg(target_arch = "wasm32")]
            autosave_committed: false,
            #[cfg(not(target_arch = "wasm32"))]
            startup_focus: StartupFocus::default(),
            #[cfg(not(target_arch = "wasm32"))]
            interruption: None,
            #[cfg(not(target_arch = "wasm32"))]
            clock: std::time::Instant::now(),
            renderer,
            #[cfg(not(target_arch = "wasm32"))]
            stage: Stage::WaitingForFocus,
            #[cfg(target_arch = "wasm32")]
            stage: Stage::Finished,
            floppy: None,
            #[cfg(not(target_arch = "wasm32"))]
            media,
            generation: None,
            reply_pending: false,
            boot: None,
            after: None,
            sample: None,
            peak: false,
            peak_started: false,
            field_boundaries_ns: None,
            display: None,
            #[cfg(not(target_arch = "wasm32"))]
            error,
            #[cfg(target_arch = "wasm32")]
            error: None,
        }
    }

    fn attach(
        self,
        app: &mut EmulatorApp,
        #[cfg(not(target_arch = "wasm32"))] ctx: &egui::Context,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        focus::watch_focus(ctx);
        app.game_fps = Some(Box::new(self));
    }

    fn seconds(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        return self.clock.elapsed().as_secs_f64();
        #[cfg(target_arch = "wasm32")]
        return exchange::host_runtime::host_now();
    }

    fn interrupted(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.interruption.is_some();
        #[cfg(target_arch = "wasm32")]
        return false;
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn awaits_browser_package(&self, game_id: &str) -> bool {
        matches!(&self.stage, Stage::BrowserPackage { previous: None, input } if input.game_id == game_id)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn record_browser_package_launch(&mut self, generation: u64) {
        if let Stage::BrowserPackage { previous, .. } = &mut self.stage {
            previous.get_or_insert(generation);
        }
    }

    pub(crate) fn observe_owner_reply(&mut self, status: HostStatus) {
        if matches!(self.stage, Stage::Floppy)
            && self
                .floppy
                .as_ref()
                .is_some_and(floppy_window::Run::sampling)
        {
            let result = validate_session(self.generation, status.generation, true)
                .and_then(|()| validate_floppy_playback(status));
            if let Err(error) = result {
                self.error.get_or_insert(error);
            }
        }
        if matches!(self.stage, Stage::Sampling(_)) {
            // A command can change speed or pause before the latest status is read.
            let result = validate_session(self.generation, status.generation, true)
                .and_then(|()| validate_running(status))
                .and_then(|()| validate_speed(status.speed, MEASUREMENT_SPEED));
            if let Err(error) = result {
                self.error.get_or_insert(error);
            }
        }
    }

    pub(crate) fn accept_reply(&mut self, reply: HostReply) {
        if let Err(error) = self.record_reply(reply) {
            self.error.get_or_insert(error);
        }
    }

    fn record_reply(&mut self, reply: HostReply) -> Result<(), String> {
        let status = reply.status;
        validate_session(self.generation, status.generation, true)?;
        if !self.reply_pending {
            return Err("Unexpected Game FPS command reply".into());
        }
        self.reply_pending = false;
        if matches!(self.stage, Stage::Floppy) {
            return self
                .floppy
                .as_mut()
                .ok_or("Missing floppy Game benchmark state")?
                .record_reply(reply);
        }
        let interrupted = self.interrupted();
        match (&mut self.stage, reply.value?) {
            (
                Stage::Boot(boot),
                HostValue::Fps(FpsValue::MixedLoadBoot {
                    signature_matches,
                    fields,
                    work_loops,
                    fault,
                }),
            ) => {
                validate_running(status)?;
                validate_speed(status.speed, BOOT_SPEED)?;
                self.boot = boot.observe(
                    signature_matches,
                    Progress::from_status(fields, work_loops, fault, status),
                )?;
            }
            (Stage::SettingSpeed(change), HostValue::Done) => change.acknowledge(status)?,
            (Stage::Sampling(_), HostValue::Fps(FpsValue::PeakStarted)) if self.peak => {
                self.peak_started = true;
            }
            (Stage::Sampling(sampler), HostValue::Fps(FpsValue::Peak(result))) if self.peak => {
                if !interrupted {
                    let result = result.ok_or("The Game FPS result was not ready")?;
                    if result.floppy.is_some() {
                        return Err("Unexpected floppy sample in Mixed Load FPS".into());
                    }
                    self.sample = Some(sampler.peak_sample(&result.boundaries)?);
                    self.field_boundaries_ns = Some(result.boundaries);
                }
            }
            (
                Stage::ReadingAfter { early_boot },
                HostValue::Fps(FpsValue::MixedLoadBoot {
                    signature_matches,
                    fields,
                    work_loops,
                    fault,
                }),
            ) if !status.running => {
                let progress = Progress::from_status(fields, work_loops, fault, status);
                if interrupted {
                    let earlier = self.boot.map(|(_, before)| before).or(*early_boot);
                    self.after = progress.validate_interrupted(signature_matches, earlier)?;
                    #[cfg(not(target_arch = "wasm32"))]
                    if self
                        .interruption
                        .is_some_and(|event| matches!(event.stage, native_focus::Phase::Timing))
                    {
                        Progress::validate_final(self.boot, self.after)?;
                    }
                } else {
                    self.after = Some(progress);
                }
            }
            _ => return Err("Unexpected Game FPS command reply".into()),
        }
        Ok(())
    }

    fn advance(
        &mut self,
        app: &mut EmulatorApp,
        ctx: &egui::Context,
        now: f64,
    ) -> Result<(), String> {
        if let Some(error) = self.error.take().or_else(|| app.file_error.clone()) {
            return Err(error);
        }
        let status = app.host.status;
        let elapsed = Duration::try_from_secs_f64(now)
            .map_err(|error| format!("Invalid Game host clock: {error}"))?;
        if app.host.error.is_some() || status.shutdown || status.halted {
            return Err("Machine owner stopped unexpectedly".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        let fullscreen =
            self.floppy.is_none() || ctx.input(|input| input.viewport().fullscreen == Some(true));
        #[cfg(target_arch = "wasm32")]
        let fullscreen = self.browser_focus.fullscreen();
        #[cfg(target_arch = "wasm32")]
        {
            let timing = match self.stage {
                Stage::Sampling(_) => self.peak_started && self.sample.is_none(),
                Stage::Floppy => self.floppy.as_ref().is_some_and(floppy_window::Run::timing),
                _ => false,
            };
            self.autosave_during_timing |= timing && app.player.package_autosave_pending();
            self.autosave_committed |= app.player.browser.rows.iter().any(|row| row.slot == "auto");
        }
        let waiting_for_foreground = self.stage.waiting_for_foreground();
        #[cfg(not(target_arch = "wasm32"))]
        let native_mixed_load = self.floppy.is_none();
        if let Some(run) = &self.floppy {
            #[cfg(target_arch = "wasm32")]
            if self.browser_focus.exited_fullscreen() {
                return Err("The floppy Game surface left fullscreen".into());
            }
            if !waiting_for_foreground && !fullscreen {
                return Err("The floppy Game window left fullscreen".into());
            }
            run.check_startup_timeout(elapsed)?;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.peak && self.floppy.is_some() && !waiting_for_foreground {
            if let Some(interruption) =
                native_focus::native_interruption(ctx, native_focus::Phase::Timing)
            {
                return Err(format!(
                    "Floppy Game interrupted by {:?}",
                    interruption.event
                ));
            }
        }
        let focused = focus::focused(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        let ready_to_launch = if matches!(self.stage, Stage::WaitingForFocus) {
            if !focused {
                // Clear the loss reported by this pass so focus can settle again.
                focus::watch_focus(ctx);
            }
            self.startup_focus.observe(focused && fullscreen, elapsed)
        } else {
            validate_session(
                self.generation,
                status.generation,
                waiting_for_foreground || focused || native_mixed_load,
            )?;
            false
        };
        #[cfg(target_arch = "wasm32")]
        validate_session(
            self.generation,
            status.generation,
            waiting_for_foreground || focused,
        )?;

        #[cfg(not(target_arch = "wasm32"))]
        if native_mixed_load && self.interruption.is_none() {
            if matches!(self.stage, Stage::WaitingForFocus) {
                self.interruption = native_focus::Interruption::initial_focus_timeout(elapsed);
                if self.interrupted() {
                    self.finish(ctx, None);
                    return Ok(());
                }
            } else if let Some(phase) = self.stage.observed_phase() {
                self.interruption = native_focus::native_interruption(ctx, phase);
            }
        }
        let interrupted = self.interrupted();
        match &mut self.stage {
            #[cfg(not(target_arch = "wasm32"))]
            Stage::WaitingForFocus if ready_to_launch => {
                if native_mixed_load || self.peak {
                    native_focus::watch_native_input(ctx);
                }
                eprintln!("The Game window gained focus. Starting the benchmark session.");
                self.media
                    .as_ref()
                    .ok_or("Missing Game FPS media")?
                    .start(app);
                self.stage = Stage::Launching(status.generation);
            }
            #[cfg(not(target_arch = "wasm32"))]
            Stage::Launching(previous) if !app.player.busy => {
                self.media
                    .as_ref()
                    .ok_or("Missing Game FPS media")?
                    .confirm(app, *previous)?;
                self.generation = Some(status.generation);
                if let Some(run) = &mut self.floppy {
                    run.set_disk(
                        app.player.mounted[0]
                            .as_deref()
                            .ok_or("Missing floppy Game ADF")?,
                    );
                    app.queue_player_disk_control(HostCommand::SetDiskReadOnly {
                        drive: 0,
                        read_only: false,
                    });
                    self.request_speed(app, BOOT_SPEED, DOUBLE_SPEED);
                    return Ok(());
                }
                self.stage = Stage::Boot(Boot::default());
                eprintln!("Game launched from the Library with the Mixed Load FPS disk in DF0.");
            }
            #[cfg(target_arch = "wasm32")]
            Stage::BrowserPackage {
                previous: Some(previous),
                input,
            } if !app.player.busy && status.generation != *previous => {
                let boot = browser::PackageBoot::observe(app, *previous, input)?;
                if let Some(workload) = input.floppy {
                    validate_writable_df0(status)?;
                    let mut run = floppy_window::Run::new(workload, elapsed, self.peak);
                    run.set_disk(&boot.disk_id);
                    self.floppy = Some(run);
                    browser::publish("amigaFloppyGameReady", wasm_bindgen::JsValue::TRUE);
                }
                self.generation = Some(status.generation);
                self.browser_boot = Some(boot);
                self.stage = Stage::BrowserWaitingForFocus;
            }
            #[cfg(target_arch = "wasm32")]
            Stage::BrowserWaitingForFocus => {
                check_running_game(app)?;
                validate_speed(status.speed, BOOT_SPEED)?;
                if focused && (self.floppy.is_none() || fullscreen) {
                    focus::watch_focus(ctx);
                    browser::publish("amigaGameFpsArmed", wasm_bindgen::JsValue::TRUE);
                    if self.floppy.is_some() {
                        self.request_speed(app, BOOT_SPEED, DOUBLE_SPEED);
                    } else {
                        self.stage = Stage::Boot(Boot::default());
                    }
                }
            }
            Stage::Boot(_) => {
                check_running_game(app)?;
                validate_speed(status.speed, BOOT_SPEED)?;
                if !interrupted && self.boot.is_some() {
                    #[cfg(not(target_arch = "wasm32"))]
                    eprintln!("Mixed Load FPS boot and guest progress confirmed.");
                    self.request_speed(app, BOOT_SPEED, DOUBLE_SPEED);
                } else if !interrupted && !self.reply_pending {
                    self.request_reply(
                        app,
                        HostCommand::Observe(HostObservation::Fps(FpsObservation::MixedLoadBoot)),
                    );
                }
            }
            Stage::SettingSpeed(change) => {
                check_running_game(app)?;
                if change.confirmed(status.speed)? && !interrupted {
                    if change.target_speed == DOUBLE_SPEED {
                        self.request_speed(app, DOUBLE_SPEED, MEASUREMENT_SPEED);
                    } else {
                        self.display =
                            Some(Display::current(ctx, app.game_appearance.screen_scale));
                        if self.floppy.is_some() {
                            self.stage = Stage::Floppy;
                            ctx.request_repaint();
                            return Ok(());
                        }
                        self.stage =
                            Stage::Sampling(Sampler::after_boot(self.boot, status.field_number)?);
                        #[cfg(not(target_arch = "wasm32"))]
                        eprintln!("Game reached 4x. Warming up before sampling.");
                    }
                }
            }
            Stage::Sampling(sampler) => {
                check_running_game(app)?;
                validate_speed(status.speed, MEASUREMENT_SPEED)?;
                self.display
                    .as_ref()
                    .ok_or("Missing Game display settings at warmup")?
                    .validate(&Display::current(ctx, app.game_appearance.screen_scale))?;
                if self.peak {
                    if self.sample.is_none()
                        && !interrupted
                        && sampler.ready_for_peak(status.field_number, now)?
                        && !self.reply_pending
                        && (!self.peak_started || status.fps_peak_ready)
                    {
                        let command = if self.peak_started {
                            HostCommand::Observe(HostObservation::Fps(FpsObservation::Peak))
                        } else {
                            HostCommand::Fps(FpsCommand::StartPeak(PeakWorkload::MixedLoad))
                        };
                        self.request_reply(app, command);
                        ctx.request_repaint();
                    }
                    if !self.peak_started {
                        ctx.request_repaint_after(Duration::from_millis(20));
                    }
                } else {
                    if let Some(wake) = sampler.observe(status.field_number, now)? {
                        ctx.request_repaint_after(wake);
                    }
                    self.sample = sampler.sample.filter(|_| !interrupted);
                }
                if self.sample.is_some() && !interrupted {
                    #[cfg(not(target_arch = "wasm32"))]
                    native_focus::stop_watching_native_input(ctx);
                    app.host.queue(HostCommand::Pause);
                    self.stage = Stage::Pausing { early_boot: None };
                    #[cfg(not(target_arch = "wasm32"))]
                    eprintln!("Game sample recorded. Waiting for the field pause.");
                }
            }
            Stage::Floppy => {
                self.display
                    .as_ref()
                    .ok_or("Missing floppy Game display settings")?
                    .validate(&Display::current(ctx, app.game_appearance.screen_scale))?;
                let run = self
                    .floppy
                    .as_mut()
                    .ok_or("Missing floppy Game benchmark state")?;
                if let Some(command) = run.advance(app, self.reply_pending, elapsed)? {
                    self.request_reply(app, command);
                } else if run.finished() {
                    self.finish(ctx, None);
                }
            }
            Stage::Pausing { early_boot } if !status.running && app.host.can_edit() => {
                let early_boot = *early_boot;
                #[cfg(not(target_arch = "wasm32"))]
                eprintln!("Game is paused. Reading final Mixed Load FPS counters.");
                self.request_reply(
                    app,
                    HostCommand::Observe(HostObservation::Fps(FpsObservation::MixedLoadBoot)),
                );
                self.stage = Stage::ReadingAfter { early_boot };
            }
            Stage::ReadingAfter { .. } if !self.reply_pending => {
                if !interrupted {
                    Progress::validate_final(self.boot, self.after)?;
                }
                self.finish(ctx, None);
            }
            _ => {}
        }
        #[cfg(not(target_arch = "wasm32"))]
        if interrupted && !self.reply_pending {
            let early_boot = match &self.stage {
                Stage::Boot(boot) => Some(boot.first()),
                Stage::SettingSpeed(_) | Stage::Sampling(_) => Some(None),
                _ => None,
            };
            if let Some(early_boot) = early_boot {
                native_focus::stop_watching_native_input(ctx);
                app.host.queue(HostCommand::Pause);
                self.stage = Stage::Pausing { early_boot };
            }
        }
        if !matches!(self.stage, Stage::Sampling(_) | Stage::Finished) {
            // Setup and final observation can wait for focus or queued commands.
            ctx.request_repaint_after(Duration::from_millis(20));
        }
        Ok(())
    }

    fn request_speed(&mut self, app: &mut EmulatorApp, previous: f64, target: f64) {
        self.stage = Stage::SettingSpeed(SpeedChange::new(previous, target));
        self.request_reply(app, HostCommand::Faster);
    }

    fn request_reply(&mut self, app: &mut EmulatorApp, command: HostCommand) {
        app.host.queue_effect(command, HostEffect::GameFpsReply);
        self.reply_pending = true;
    }

    fn finish(&mut self, ctx: &egui::Context, error: Option<String>) {
        self.stage = Stage::Finished;
        focus::stop_watching_focus(ctx);
        let report = serde_json::json!({
            "error": error,
            "generation": self.generation.unwrap_or_default(),
            "sample": self.sample,
            "field_boundaries_ns": self.field_boundaries_ns,
            "boot_first": self.boot.map(|(first, _)| first),
            "guest_before": self.boot.map(|(_, before)| before),
            "guest_after": self.after,
            "renderer": self.renderer,
            "display": self.display,
        });
        #[cfg(not(target_arch = "wasm32"))]
        let report = {
            native_focus::stop_watching_native_input(ctx);
            let mut report = report;
            if let Some(interruption) = self.interruption {
                report["interruption"] = serde_json::json!(interruption);
            }
            report
        };
        let report = self.floppy.as_ref().map_or(report, |run| {
            run.report(
                error,
                self.generation,
                &self.renderer,
                self.display.as_ref(),
            )
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut report = report;
            if let Some(media) = self.media.as_ref().filter(|_| self.generation.is_some()) {
                report["boot_mode"] = serde_json::json!(native_library::BOOT_MODE);
                report["managed_disk"] = serde_json::json!(media.relative_disk());
            }
            if let Err(error) = std::fs::write(&self.result_path, report.to_string()) {
                eprintln!("Could not write Game FPS result: {error}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut report = report;
            if let Some(boot) = &self.browser_boot {
                report["boot_mode"] = serde_json::json!("package-start-df0");
                report["package_boot"] = serde_json::json!(boot);
                report["autosave"] = serde_json::json!({
                    "active_during_timing": self.autosave_during_timing,
                    "committed_before_report": self.autosave_committed
                });
            }
            browser::publish(
                "amigaGameFpsResult",
                wasm_bindgen::JsValue::from_str(&report.to_string()),
            );
        }
    }
}

fn check_running_game(app: &EmulatorApp) -> Result<(), String> {
    let game_visible = app.player.screen == PlayerScreen::Session;
    #[cfg(not(target_arch = "wasm32"))]
    let game_visible = game_visible && app.view_mode == ViewMode::ScreenOnly;
    progress::validate_game_view(game_visible, app.host.pause_requested())?;
    validate_running(app.host.status)
}

pub(crate) fn update(app: &mut EmulatorApp, ctx: &egui::Context) {
    if ctx.output(|output| output.num_completed_passes != 0) {
        return;
    }
    if let Some(mut run) = app.game_fps.take() {
        if !matches!(run.stage, Stage::Finished) {
            if let Err(error) = run.advance(app, ctx, run.seconds()) {
                run.finish(ctx, Some(error));
            }
        }
        app.game_fps = Some(run);
    }
}

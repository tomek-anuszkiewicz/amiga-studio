//! Browser owner execution uses the Player's machine and playback scheduler.

use super::MachineOwner;
use crate::commands::{HostCommand, HostRequest};
use machine_loop::A500Machine;

pub(super) struct ExplicitStep;

impl MachineOwner {
    pub fn new(machine: Box<A500Machine>) -> Self {
        Self::with_machine(machine)
    }

    /// The page delivers overlap transitions even while GUI painting is suspended.
    pub(crate) fn set_game_overlap(&mut self, overlapping: bool) {
        if overlapping {
            if self.resume_after_overlap.is_none() {
                self.resume_after_overlap = Some(
                    self.machine.running && !self.machine.pause_at_field && !self.manually_paused,
                );
                self.machine.stop();
                self.release_gameplay();
                self.cancel_picture_request();
            }
        } else if self.resume_after_overlap.take() == Some(true) {
            self.run();
        }
    }

    #[cfg(feature = "browser-test-observation")]
    pub(crate) fn game_overlapping(&self) -> bool {
        self.resume_after_overlap.is_some()
    }

    #[cfg(feature = "browser-test-observation")]
    pub(crate) fn df0_track_zero(&self) -> Option<(&machine_loop::floppy::Track, u32)> {
        let drive = self.machine.floppy.drive(0);
        let tracks = *drive.tracks();
        Some((
            tracks.as_ref()?.first()?,
            self.video_standard().color_clock_hz(),
        ))
    }

    pub(super) fn continuous_run(&self) -> bool {
        self.machine.running
    }

    pub(super) fn start_execution(&mut self) {
        self.machine.run();
    }

    pub(super) fn request_execution_pause(&mut self) {
        self.machine.request_pause();
    }

    pub(super) fn advance_playback(&mut self, now: f64, elapsed: impl Fn() -> f64) -> bool {
        self.advance_game(now, elapsed)
    }

    #[cfg(feature = "browser-test-observation")]
    pub(crate) fn arm_emulation_failure(&mut self) {
        self.playback.arm_emulation_failure();
    }

    pub(super) fn track_explicit_step(&self, _command: &HostCommand) -> ExplicitStep {
        ExplicitStep
    }

    pub(super) fn finish_explicit_step(&mut self, _step: ExplicitStep, _succeeded: bool) -> bool {
        false
    }

    pub(super) fn check_view_request(&self, _request: &HostRequest) -> Result<(), String> {
        Ok(())
    }

    pub(super) fn observes_stopped_machine(_command: &HostCommand) -> bool {
        false
    }

    pub(super) fn view_switch_pending(&self) -> bool {
        false
    }

    pub(super) fn complete_view_switch(&mut self) {}

    pub(super) fn clear_debugger(&mut self) {}

    pub(super) fn reset_view_tracking(&mut self, _cold: bool) {}

    pub(in crate::worker::machine) fn synchronize_restored_view(&mut self) {}

    #[cfg(feature = "fps-benchmark")]
    pub(super) fn floppy_observed_at(&self) -> Result<std::time::Duration, String> {
        std::time::Duration::try_from_secs_f64(crate::clock::host_now())
            .map_err(|error| format!("Invalid browser worker clock: {error}"))
    }
}

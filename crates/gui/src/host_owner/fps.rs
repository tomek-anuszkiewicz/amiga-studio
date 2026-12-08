//! Handle benchmark commands and collect observations from the live machine.

use super::MachineOwner;

impl MachineOwner {
    #[cfg(not(target_arch = "wasm32"))]
    fn floppy_observed_at(&self) -> Result<std::time::Duration, String> {
        Ok(self.floppy_clock.elapsed())
    }

    pub(super) fn observe_fps(
        &self,
        observation: crate::session::FpsObservation,
    ) -> Result<crate::session::FpsValue, String> {
        use crate::session::{self, FloppyFpsObservation, FpsObservation, FpsValue};

        let machine = &self.machine;
        match observation {
            FpsObservation::MixedLoadBoot => Ok(session::observe_boot(&machine.physical_memory)),
            FpsObservation::Peak => self
                .fps_peak
                .as_ref()
                .ok_or_else(|| "The FPS observation was not started".to_owned())?
                .result()
                .map(FpsValue::Peak),
            FpsObservation::Floppy => {
                let observed_at = self.floppy_observed_at()?;
                let drive = machine.floppy.drive(0);
                let guest = session::observe_floppy_guest(&machine.physical_memory);
                Ok(FpsValue::Floppy(FloppyFpsObservation {
                    marker: guest.marker,
                    transfers: guest.transfers,
                    fault: guest.fault,
                    write_idle: guest.write_idle,
                    ready: drive.selected && drive.is_ready(),
                    observed_at,
                    write_protected: drive.write_protected,
                    write_gate_open: machine.paula.pins.disk_write_enable,
                    write_pending: self.disks.waiting_for_write(),
                }))
            }
        }
    }

    pub(super) fn apply_fps(
        &mut self,
        command: crate::session::FpsCommand,
    ) -> Result<crate::session::FpsValue, String> {
        use crate::session::{self, FpsCommand, FpsValue};

        match command {
            FpsCommand::StartPeak(workload) => {
                if self.fps_peak.is_some() {
                    return Err("The session already started an FPS observation".into());
                }
                if !self.gameplay_enabled() || self.playback.speed() != crate::playback::MAX_SPEED {
                    return Err("Peak FPS requires continuous 4x Game playback".into());
                }
                self.fps_peak = Some(session::PeakMeasurement::new(workload));
                Ok(FpsValue::PeakStarted)
            }
            FpsCommand::PauseBetweenFloppyWrites => {
                session::validate_floppy_playback(self.status())?;
                let guest = session::observe_floppy_guest(&self.machine.physical_memory);
                let can_pause = session::floppy_write_idle(guest)?
                    && !self.machine.paula.pins.disk_write_enable;
                if can_pause {
                    self.pause();
                }
                Ok(FpsValue::FloppyPauseRequested(can_pause))
            }
        }
    }
}

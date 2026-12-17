//! Handle benchmark commands and collect observations from the live machine.

use super::MachineOwner;
use crate::fps::{
    observe_guest, validate_floppy_playback, FieldTrace, FloppyFpsObservation, FloppyGuest,
    FloppyObservation, FloppySampler, FloppyWorkload, FpsCommand, FpsObservation, FpsValue,
    PeakResult, PeakWorkload,
};
use machine_loop::memory_bus::MemoryState;
use machine_loop::A500Machine;
use std::time::Duration;

impl MachineOwner {
    #[cfg(not(target_arch = "wasm32"))]
    fn floppy_observed_at(&self) -> Result<Duration, String> {
        Ok(self.floppy_clock.elapsed())
    }

    pub(super) fn observe_fps(&self, observation: FpsObservation) -> Result<FpsValue, String> {
        let machine = &self.machine;
        match observation {
            FpsObservation::MixedLoadBoot => Ok(observe_boot(&machine.memory_bus.memory)),
            FpsObservation::Peak => self
                .fps_peak
                .as_ref()
                .ok_or_else(|| "The FPS observation was not started".to_owned())?
                .result()
                .map(FpsValue::Peak),
            FpsObservation::Floppy => {
                let observed_at = self.floppy_observed_at()?;
                let drive = machine.floppy.drive(0);
                let guest = observe_floppy_guest(&machine.memory_bus.memory);
                Ok(FpsValue::Floppy(FloppyFpsObservation {
                    marker: guest.marker,
                    transfers: guest.transfers,
                    fault: guest.fault,
                    write_idle: guest.write_idle,
                    ready: drive.selected && drive.is_ready(),
                    observed_at,
                    write_protected: drive.write_protected,
                    write_gate_open: machine.memory_bus.paula.pins.disk_write_enable,
                    write_pending: self.disk_write_pending(0),
                }))
            }
        }
    }

    pub(super) fn apply_fps(&mut self, command: FpsCommand) -> Result<FpsValue, String> {
        match command {
            FpsCommand::StartPeak(workload) => {
                if self.fps_peak.is_some() {
                    return Err("The session already started an FPS observation".into());
                }
                if !self.gameplay_enabled()
                    || self.playback.speed() != crate::worker::playback::MAX_SPEED
                {
                    return Err("Peak FPS requires continuous 4x Game playback".into());
                }
                self.fps_peak = Some(PeakMeasurement::new(workload));
                Ok(FpsValue::PeakStarted)
            }
            FpsCommand::PauseBetweenFloppyWrites => {
                validate_floppy_playback(self.status())?;
                let guest = observe_floppy_guest(&self.machine.memory_bus.memory);
                let can_pause = floppy_write_idle(guest)?
                    && !self.machine.memory_bus.paula.pins.disk_write_enable;
                if can_pause {
                    self.pause();
                }
                Ok(FpsValue::FloppyPauseRequested(can_pause))
            }
        }
    }
}

fn observe_boot(memory: &MemoryState) -> FpsValue {
    const PAYLOAD: &[u8] =
        include_bytes!("../../../../../tests/fps/mixed_load_fps/fixtures/program.bin");
    const ENTRY_ADDRESS: u32 = 0x1000;
    const SIGNATURE_BYTES: usize = 16;
    const STATS_ADDRESS: u32 = 0x8000;
    const WORK_OFFSET: usize = 4;
    const FAULT_OFFSET: usize = 36;

    // Debug reads observe physical memory without touching guest bus state.
    let signature_matches =
        PAYLOAD[..SIGNATURE_BYTES]
            .iter()
            .enumerate()
            .all(|(offset, &expected)| {
                memory.read_byte_debug(ENTRY_ADDRESS + offset as u32) == expected
            });
    let read = |offset| {
        u32::from_be_bytes(std::array::from_fn(|index| {
            memory.read_byte_debug(STATS_ADDRESS + (offset + index) as u32)
        }))
    };
    FpsValue::MixedLoadBoot {
        signature_matches,
        fields: read(0),
        work_loops: read(WORK_OFFSET),
        fault: read(FAULT_OFFSET),
    }
}

fn observe_floppy_guest(memory: &MemoryState) -> FloppyGuest {
    observe_guest(|address| memory.read_chip_word_debug(address))
}

fn floppy_write_idle(guest: FloppyGuest) -> Result<bool, String> {
    if guest.marker != FloppyWorkload::Write.marker() || guest.fault != 0 || guest.transfers == 0 {
        return Err("The floppy write guest lost its progress before pausing".into());
    }
    Ok(guest.write_idle)
}

#[derive(Debug)]
enum Observer {
    MixedLoad(FieldTrace),
    Floppy(FloppySampler),
}

#[derive(Debug)]
pub(super) struct PeakMeasurement {
    observer: Observer,
    result: Option<Result<PeakResult, String>>,
}

impl PeakMeasurement {
    pub(super) fn new(workload: PeakWorkload) -> Self {
        let observer = match workload {
            PeakWorkload::MixedLoad => Observer::MixedLoad(FieldTrace::default()),
            PeakWorkload::Floppy(workload) => {
                Observer::Floppy(FloppySampler::new(Some(workload.marker())).with_peak())
            }
        };
        Self {
            observer,
            result: None,
        }
    }

    pub(super) fn observing(&self) -> bool {
        self.result.is_none()
    }

    pub(super) fn record(&mut self, machine: &A500Machine, now: Result<Duration, String>) {
        self.result = now.and_then(|now| self.observe(machine, now)).transpose();
    }

    pub(super) fn result(&self) -> Result<Option<PeakResult>, String> {
        self.result.clone().transpose()
    }

    fn observe(
        &mut self,
        machine: &A500Machine,
        now: Duration,
    ) -> Result<Option<PeakResult>, String> {
        let field = machine.memory_bus.denise.frame_builder.frame_number;
        match &mut self.observer {
            Observer::MixedLoad(trace) => Ok(trace.record(field, now)?.then(|| PeakResult {
                boundaries: std::mem::take(trace).into_boundaries(),
                floppy: None,
            })),
            Observer::Floppy(sampler) => {
                let drive = machine.floppy.drive(0);
                if drive.write_protected {
                    return Err("DF0 became physically write protected during timing".into());
                }
                let point = FloppyObservation {
                    field,
                    guest: observe_floppy_guest(&machine.memory_bus.memory),
                    ready: drive.selected && drive.is_ready(),
                };
                let Some(sample) = sampler.observe(now, point)? else {
                    return Ok(None);
                };
                let boundaries = sampler.take_trace().ok_or("Missing floppy field trace")?;
                Ok(Some(PeakResult {
                    boundaries,
                    floppy: Some(sample),
                }))
            }
        }
    }
}

//! Record field boundaries on the machine owner's clock before presentation.

use super::floppy_window::{FieldTrace, FloppySampler, Observation};
use super::{observe_floppy_guest, PeakResult, PeakWorkload};
use machine_loop::A500Machine;
use std::time::Duration;

#[derive(Debug)]
enum Observer {
    MixedLoad(FieldTrace),
    Floppy(FloppySampler),
}

#[derive(Debug)]
pub(crate) struct PeakMeasurement {
    observer: Observer,
    result: Option<Result<PeakResult, String>>,
}

impl PeakMeasurement {
    pub(crate) fn new(workload: PeakWorkload) -> Self {
        let observer = match workload {
            PeakWorkload::MixedLoad => Observer::MixedLoad(FieldTrace::default()),
            PeakWorkload::Floppy(workload) => Observer::Floppy(workload.peak_sampler()),
        };
        Self {
            observer,
            result: None,
        }
    }

    pub(crate) fn observing(&self) -> bool {
        self.result.is_none()
    }

    pub(crate) fn record(&mut self, machine: &A500Machine, now: Result<Duration, String>) {
        self.result = now.and_then(|now| self.observe(machine, now)).transpose();
    }

    pub(crate) fn result(&self) -> Result<Option<PeakResult>, String> {
        self.result.clone().transpose()
    }

    fn observe(
        &mut self,
        machine: &A500Machine,
        now: Duration,
    ) -> Result<Option<PeakResult>, String> {
        let field = machine.denise.frame_builder.frame_number;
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
                let point = Observation {
                    field,
                    guest: observe_floppy_guest(&machine.physical_memory),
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

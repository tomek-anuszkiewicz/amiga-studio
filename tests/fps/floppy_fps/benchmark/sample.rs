//! One monotonic host-time sample with observations at all three boundaries.

#[path = "../../runners/field_trace.rs"]
mod field_trace;

pub use field_trace::FieldTrace;
use serde::Serialize;
use std::time::Duration;

pub const READ_MARKER: u16 = 0x4651;
pub const WRITE_MARKER: u16 = 0x4652;

const SETTLING: Duration = Duration::from_secs(1);
const MIDPOINT: Duration = Duration::from_secs(2);
const WINDOW: Duration = Duration::from_secs(4);
const BOUNDARY_TOLERANCE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Guest {
    pub marker: u16,
    pub transfers: u16,
    pub fault: u16,
    pub write_idle: bool,
}

pub fn observe_guest(mut read_word: impl FnMut(u32) -> u16) -> Guest {
    Guest {
        marker: read_word(0x3000),
        transfers: read_word(0x3002),
        fault: read_word(0x3004),
        write_idle: read_word(0x3006) == 1,
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Observation {
    pub field: u64,
    pub guest: Guest,
    pub ready: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Sample {
    pub start: Observation,
    pub midpoint: Observation,
    pub end: Observation,
    pub midpoint_seconds: f64,
    pub seconds: f64,
    pub fields: u64,
    pub fps: f64,
}

#[derive(Debug)]
enum Stage {
    Waiting,
    Settling(Duration),
    Measuring {
        start: (Duration, Observation),
        midpoint: Option<(Duration, Observation)>,
    },
}

#[derive(Debug)]
pub struct Sampler {
    transfer_marker: Option<u16>,
    stage: Stage,
    last_observed_at: Duration,
    trace: Option<FieldTrace>,
}

impl Sampler {
    pub fn new(transfer_marker: Option<u16>) -> Self {
        Self {
            transfer_marker,
            stage: Stage::Waiting,
            last_observed_at: Duration::ZERO,
            trace: None,
        }
    }

    pub fn with_peak(mut self) -> Self {
        self.trace = Some(FieldTrace::default());
        self
    }

    pub fn take_trace(&mut self) -> Option<Vec<(u64, u64)>> {
        self.trace.take().map(FieldTrace::into_boundaries)
    }

    pub fn sampling_started(&self) -> bool {
        matches!(self.stage, Stage::Measuring { .. })
    }

    /// Sample using time elapsed from a fixed origin on the measuring host's clock.
    pub fn observe(&mut self, now: Duration, point: Observation) -> Result<Option<Sample>, String> {
        if now < self.last_observed_at {
            return Err("The floppy sample clock moved backwards".into());
        }
        self.last_observed_at = now;
        if let Some(marker) = self.transfer_marker {
            if point.guest.marker == marker && point.guest.fault != 0 {
                return Err(format!("Guest floppy fault {}", point.guest.fault));
            }
            if !point.ready || point.guest.marker != marker || point.guest.transfers == 0 {
                if matches!(self.stage, Stage::Waiting) {
                    return Ok(None);
                }
                return Err("DF0 or the guest transfer workload stopped during the sample".into());
            }
        }
        let window = if self.trace.is_some() {
            field_trace::HORIZON
        } else {
            WINDOW
        };
        let midpoint_cutoff = if self.trace.is_some() {
            window / 2
        } else {
            MIDPOINT
        };
        match &mut self.stage {
            Stage::Waiting => self.stage = Stage::Settling(now),
            Stage::Settling(since) if now - *since >= SETTLING => {
                if let Some(trace) = &mut self.trace {
                    trace.record(point.field, now)?;
                }
                self.stage = Stage::Measuring {
                    start: (now, point),
                    midpoint: None,
                };
            }
            Stage::Measuring { start, midpoint } => {
                let elapsed = now - start.0;
                if let Some(trace) = &mut self.trace {
                    trace.record(point.field, now)?;
                }
                if midpoint.is_none() && elapsed >= midpoint_cutoff {
                    if elapsed > midpoint_cutoff + BOUNDARY_TOLERANCE {
                        return Err("The runner missed the midpoint of the floppy sample".into());
                    }
                    check_progress(start.1, point, self.transfer_marker.is_some())?;
                    *midpoint = Some((now, point));
                }
                if elapsed >= window {
                    if elapsed > window + BOUNDARY_TOLERANCE {
                        return Err("The runner missed the end of the floppy sample".into());
                    }
                    let midpoint = midpoint.ok_or("Missing floppy sample midpoint")?;
                    check_progress(midpoint.1, point, self.transfer_marker.is_some())?;
                    let seconds = elapsed.as_secs_f64();
                    let fields = point.field - start.1.field;
                    return Ok(Some(Sample {
                        start: start.1,
                        midpoint: midpoint.1,
                        end: point,
                        midpoint_seconds: (midpoint.0 - start.0).as_secs_f64(),
                        seconds,
                        fields,
                        fps: fields as f64 / seconds,
                    }));
                }
            }
            _ => {}
        }
        Ok(None)
    }
}

fn check_progress(
    earlier: Observation,
    later: Observation,
    transferring: bool,
) -> Result<(), String> {
    if later.field <= earlier.field {
        return Err("No completed PAL fields in one half of the floppy sample".into());
    }
    if transferring && later.guest.transfers <= earlier.guest.transfers {
        return Err("No successful transfers in one half of the floppy sample".into());
    }
    Ok(())
}

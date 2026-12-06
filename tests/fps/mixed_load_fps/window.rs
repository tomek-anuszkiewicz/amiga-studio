//! Observe Mixed Load FPS boot, warm up, and time completed fields in Game.

use crate::host_commands::HostStatus;
use serde::Serialize;
use std::time::Duration;

use super::super::progress::MEASUREMENT_SPEED;

#[cfg(feature = "fps-benchmark")]
pub fn observe_boot(memory: &physical_memory::PhysicalMemory) -> crate::session::FpsValue {
    use crate::session::FpsValue;

    const PAYLOAD: &[u8] = include_bytes!("fixtures/program.bin");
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub(in super::super) fields: u32,
    pub(in super::super) work_loops: u32,
    pub(in super::super) fault: u32,
    pub(in super::super) cck: u64,
    pub(in super::super) field_number: u64,
}

impl Progress {
    pub(in super::super) fn from_status(
        fields: u32,
        work_loops: u32,
        fault: u32,
        status: HostStatus,
    ) -> Self {
        Self {
            fields,
            work_loops,
            fault,
            cck: status.cck,
            field_number: status.field_number,
        }
    }

    pub(in super::super) fn validate_final(
        boot: Option<(Self, Self)>,
        after: Option<Self>,
    ) -> Result<(), String> {
        let (_, before) = boot.ok_or("Missing confirmed boot progress")?;
        let after = after.ok_or("Missing final guest progress")?;
        if !after.advances(before) {
            return Err("Guest failed to advance or entered its exception handler".into());
        }
        Ok(())
    }

    pub(in super::super) fn advances(self, earlier: Self) -> bool {
        self.fields > earlier.fields
            && self.work_loops > earlier.work_loops
            && self.cck > earlier.cck
            && self.field_number > earlier.field_number
            && self.fault == 0
            && earlier.fault == 0
    }

    pub(in super::super) fn validate_interrupted(
        self,
        signature_matches: bool,
        earlier: Option<Self>,
    ) -> Result<Option<Self>, String> {
        if !signature_matches {
            if earlier.is_some() {
                return Err("The Mixed Load FPS boot signature disappeared".into());
            }
            return Ok(None);
        }
        if self.fault != 0 {
            return Err("Mixed Load FPS reported a guest fault".into());
        }
        if earlier.is_some_and(|earlier| {
            self.fields < earlier.fields
                || self.work_loops < earlier.work_loops
                || self.cck < earlier.cck
                || self.field_number < earlier.field_number
        }) {
            return Err("Interrupted Game guest counters went backwards".into());
        }
        Ok(Some(self))
    }
}

#[derive(Debug, Default)]
pub struct Boot {
    first: Option<Progress>,
}

impl Boot {
    #[cfg(not(target_arch = "wasm32"))]
    pub(in super::super) fn first(&self) -> Option<Progress> {
        self.first
    }

    pub(in super::super) fn observe(
        &mut self,
        signature_matches: bool,
        progress: Progress,
    ) -> Result<Option<(Progress, Progress)>, String> {
        if !signature_matches {
            self.first = None;
            return Ok(None);
        }
        if progress.fault != 0 {
            return Err("Mixed Load FPS reported a fault during boot".into());
        }
        let first = *self.first.get_or_insert(progress);
        Ok(progress.advances(first).then_some((first, progress)))
    }
}

const WARMUP_FIELDS: u64 = 32;
const SAMPLE_SECONDS: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Sample {
    warmup_start_field: u64,
    start_field: u64,
    end_field: u64,
    seconds: f64,
    speed: f64,
}

#[derive(Debug)]
pub struct Sampler {
    warmup_start_field: u64,
    last_field: u64,
    start: Option<(u64, f64)>,
    pub(in super::super) sample: Option<Sample>,
}

impl Sampler {
    #[cfg(not(target_arch = "wasm32"))]
    pub(in super::super) fn phase(&self) -> super::super::focus::native::Phase {
        use super::super::focus::native::Phase;
        if self.start.is_some() {
            Phase::Timing
        } else {
            Phase::Warmup
        }
    }

    pub(in super::super) fn after_boot(
        boot: Option<(Progress, Progress)>,
        field_number: u64,
    ) -> Result<Self, String> {
        let (_, before) = boot.ok_or("Missing confirmed boot progress")?;
        if field_number < before.field_number {
            return Err("The owner's completed-field counter went backwards".into());
        }
        Ok(Self::new(field_number))
    }

    pub(in super::super) fn new(warmup_start_field: u64) -> Self {
        Self {
            warmup_start_field,
            last_field: warmup_start_field,
            start: None,
            sample: None,
        }
    }

    pub(in super::super) fn ready_for_peak(
        &mut self,
        field: u64,
        now: f64,
    ) -> Result<bool, String> {
        if field < self.last_field {
            return Err("The owner's completed-field counter went backwards".into());
        }
        self.last_field = field;
        if field - self.warmup_start_field < WARMUP_FIELDS {
            return Ok(false);
        }
        self.start.get_or_insert((field, now));
        Ok(true)
    }

    pub(in super::super) fn peak_sample(
        &self,
        boundaries: &[(u64, u64)],
    ) -> Result<Sample, String> {
        let &(start_field, _) = boundaries.first().ok_or("Missing peak FPS start field")?;
        let &(end_field, end_ns) = boundaries.last().ok_or("Missing peak FPS end field")?;
        Ok(Sample {
            warmup_start_field: self.warmup_start_field,
            start_field,
            end_field,
            seconds: Duration::from_nanos(end_ns).as_secs_f64(),
            speed: MEASUREMENT_SPEED,
        })
    }

    /// Return the time until the deadline, even if the next status shows the same field.
    pub(in super::super) fn observe(
        &mut self,
        field_number: u64,
        now: f64,
    ) -> Result<Option<Duration>, String> {
        if self.sample.is_some() {
            return Ok(None);
        }
        if field_number < self.last_field {
            return Err("The owner's completed-field counter went backwards".into());
        }
        self.last_field = field_number;
        if field_number - self.warmup_start_field < WARMUP_FIELDS {
            return Ok(None);
        }
        let (start_field, started_at) = *self.start.get_or_insert((field_number, now));
        let elapsed = now - started_at;
        if elapsed < SAMPLE_SECONDS {
            return Ok(Some(Duration::from_secs_f64(SAMPLE_SECONDS - elapsed)));
        }
        self.sample = Some(Sample {
            warmup_start_field: self.warmup_start_field,
            start_field,
            end_field: field_number,
            seconds: elapsed,
            speed: MEASUREMENT_SPEED,
        });
        Ok(None)
    }
}

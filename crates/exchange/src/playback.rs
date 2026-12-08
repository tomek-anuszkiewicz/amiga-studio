//! Host pacing and telemetry for complete video fields.

use std::time::Duration;

use crate::host_input::{InputConsumer, InputQueue, DELIVERIES_PER_FIELD};
use config::VideoStandard;
use machine_loop::execution::MAX_FRAME_SLICE_CCK;
use machine_loop::A500Machine;

const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
pub const MIN_SPEED: f64 = SPEEDS[0];
pub const MAX_SPEED: f64 = SPEEDS[SPEEDS.len() - 1];
const NORMAL_SPEED_INDEX: usize = 2;
const FPS_SAMPLE_SECONDS: f64 = 1.0;
const PAL_PRESENTATION_HZ: f64 = 50.0;
const NTSC_PRESENTATION_HZ: f64 = 60.0;

#[derive(Debug)]
pub struct Playback {
    speed_index: usize,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    pub(crate) uncapped_test_run: bool,
    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    fail_next_slice: bool,
    next_field_time: Option<f64>,
    presentation_start: Option<f64>,
    last_presentation_slot: u64,
    sample_start: Option<f64>,
    sample_fields: u64,
    fps: f64,
    delivery_index: u32,
    field_span: u32,
    field_origin: u64,
    pub input_deliveries: u64,
    pub last_input_cck: u64,
    pub(crate) input: InputConsumer,
    pub(crate) collected_input: InputQueue,
    pub(crate) reset_seen: bool,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            speed_index: NORMAL_SPEED_INDEX,
            #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
            uncapped_test_run: std::env::args_os()
                .nth(1)
                .is_some_and(|argument| argument == "--test-native-e2e"),
            #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
            fail_next_slice: false,
            next_field_time: None,
            presentation_start: None,
            last_presentation_slot: 0,
            sample_start: None,
            sample_fields: 0,
            fps: 0.0,
            delivery_index: 0,
            field_span: 0,
            field_origin: 0,
            input_deliveries: 0,
            last_input_cck: 0,
            input: Default::default(),
            collected_input: Default::default(),
            reset_seen: false,
        }
    }
}

impl Playback {
    #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
    pub(crate) fn arm_emulation_failure(&mut self) {
        self.fail_next_slice = true;
    }

    pub fn speed(&self) -> f64 {
        SPEEDS[self.speed_index]
    }

    pub fn fps(&self) -> f64 {
        self.fps
    }

    pub fn slower(&mut self) {
        self.set_speed_index(self.speed_index.saturating_sub(1));
    }

    pub fn faster(&mut self) {
        self.set_speed_index((self.speed_index + 1).min(SPEEDS.len() - 1));
    }

    fn set_speed_index(&mut self, index: usize) {
        if index != self.speed_index {
            self.speed_index = index;
            self.next_field_time = None;
            self.presentation_start = None;
            self.last_presentation_slot = 0;
        }
    }

    /// Executes one bounded slice and reports a host presentation opportunity.
    pub(crate) fn advance(
        &mut self,
        now: f64,
        machine: &mut A500Machine,
        elapsed: impl Fn() -> f64,
        mut advance: impl FnMut(&mut A500Machine, usize) -> usize,
    ) -> bool {
        #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
        let fail_next_slice = self.fail_next_slice;
        #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
        let mut advance = |machine: &mut A500Machine, budget| {
            let before = machine.cck;
            let retired = advance(machine, budget);
            if fail_next_slice && machine.cck != before {
                config::fatal_emulation_error(format_args!(
                    "Browser verification fault in emulation advance (CCK {before} to {})",
                    machine.cck,
                ));
            }
            retired
        };
        self.reset_seen = false;
        let reset_generation = machine.disk_activity_generation;
        if !machine.running {
            self.reset_timing();
            return true;
        }

        let sample_start = *self.sample_start.get_or_insert(now);
        let sample_elapsed = now - sample_start;
        if sample_elapsed >= FPS_SAMPLE_SECONDS {
            self.fps = self.sample_fields as f64 / sample_elapsed;
            self.sample_fields = 0;
            self.sample_start = Some(now);
        }

        #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
        let paced = !self.uncapped_test_run;
        #[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
        let paced = false;
        #[cfg(not(any(
            all(not(target_arch = "wasm32"), feature = "native-app-tests"),
            all(target_arch = "wasm32", feature = "browser-test-observation")
        )))]
        let paced = true;
        let accelerated = paced && self.speed_index > NORMAL_SPEED_INDEX;
        let standard = machine.config.video_standard();
        let presentation_period = 1.0 / presentation_hz(standard);
        self.presentation_start.get_or_insert(now);
        self.next_field_time.get_or_insert(now);
        if paced && now < self.wake_time(now) && !machine.pause_at_field {
            return accelerated && self.presentation_due(now, standard);
        }
        let mut deadline = self.next_field_time.unwrap_or(now);
        if accelerated {
            // A stalled host may catch up at most one presentation interval.
            deadline = deadline.max(now - presentation_period);
        }
        let frame = machine.denise.frame_builder.frame_number;
        if self.field_span == 0 && !machine.denise.sync.field_started() {
            // Align the first grid with receiver field assembly, including after reset.
            // A guest suppressing synchronization must not prevent input indefinitely.
            let start_cck = machine.cck;
            let limit = machine.agnus.field_ccks() / DELIVERIES_PER_FIELD;
            while machine.running
                && !machine.denise.sync.field_started()
                && machine.cck.wrapping_sub(start_cck) < u64::from(limit)
            {
                advance(machine, 1);
                if machine.disk_activity_generation != reset_generation {
                    self.reset_timing();
                    self.reset_seen = true;
                    return true;
                }
            }
            deadline += machine.cck.wrapping_sub(start_cck) as f64
                / (f64::from(standard.color_clock_hz()) * self.speed());
        }
        let cck = machine.cck;
        if self.delivery_index == DELIVERIES_PER_FIELD {
            // Guest beam writes may prolong a field indefinitely. Keep serving input.
            self.delivery_index = 0;
        }
        if self.delivery_index == 0 {
            self.field_span = machine.agnus.field_ccks();
            self.field_origin = cck;
        }
        if self.delivery_index < DELIVERIES_PER_FIELD {
            self.input_deliveries = self.input_deliveries.wrapping_add(1);
            self.last_input_cck = cck;
            while let Some(event) = self.collected_input.pop() {
                self.input.pending.push(event);
            }
            self.delivery_index += 1;
        }
        let target = self.field_origin.wrapping_add(
            u64::from(self.field_span) * u64::from(self.delivery_index)
                / u64::from(DELIVERIES_PER_FIELD),
        );
        let budget = target.wrapping_sub(cck).min(MAX_FRAME_SLICE_CCK as u64) as usize;
        self.input.run_slice(machine, budget, advance);
        let executed = machine.cck.wrapping_sub(cck);
        if machine.disk_activity_generation != reset_generation {
            self.collected_input.clear();
            self.input.pending.clear();
            self.reset_timing();
            self.reset_seen = true;
            return true;
        }
        let fields = machine
            .denise
            .frame_builder
            .frame_number
            .wrapping_sub(frame);
        self.sample_fields = self.sample_fields.wrapping_add(fields);
        if !machine.running {
            self.reset_timing();
            return true;
        }
        let period = executed as f64 / (f64::from(standard.color_clock_hz()) * self.speed());
        deadline += period;
        self.next_field_time = Some(if accelerated {
            deadline
        } else {
            deadline.max(now)
        });
        if fields != 0 {
            self.delivery_index = 0;
        }
        if accelerated {
            self.presentation_due(now + elapsed(), standard)
        } else {
            fields != 0
        }
    }

    /// Takes one opportunity for the newest elapsed slot and skips earlier slots.
    pub fn presentation_due(&mut self, now: f64, standard: VideoStandard) -> bool {
        let start = *self.presentation_start.get_or_insert(now);
        let elapsed_slots = (now - start) * presentation_hz(standard);
        // Permit rounding error when a controlled clock lands exactly on a slot.
        let slot =
            (elapsed_slots + 4.0 * f64::EPSILON * elapsed_slots.abs().max(1.0)).floor() as u64;
        if slot <= self.last_presentation_slot {
            return false;
        }
        self.last_presentation_slot = slot;
        true
    }

    pub(crate) fn reset_timing(&mut self) {
        self.next_field_time = None;
        self.presentation_start = None;
        self.last_presentation_slot = 0;
        self.sample_start = None;
        self.sample_fields = 0;
        self.fps = 0.0;
        self.delivery_index = 0;
        self.field_span = 0;
    }

    fn wake_time(&self, now: f64) -> f64 {
        self.next_field_time.unwrap_or(now)
    }

    /// Host-worker wait without the GUI integration's predicted-frame adjustment.
    pub(crate) fn worker_delay(&self, now: f64, standard: VideoStandard) -> Duration {
        #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
        if self.uncapped_test_run {
            return Duration::ZERO;
        }
        if cfg!(all(
            target_arch = "wasm32",
            feature = "browser-test-observation"
        )) {
            return Duration::ZERO;
        }
        let mut wake = self.wake_time(now);
        if self.speed_index > NORMAL_SPEED_INDEX {
            if let Some(start) = self.presentation_start {
                let next =
                    start + (self.last_presentation_slot + 1) as f64 / presentation_hz(standard);
                wake = wake.min(next);
            }
        }
        Duration::from_secs_f64((wake - now).max(0.0))
    }
}

fn presentation_hz(standard: VideoStandard) -> f64 {
    match standard {
        VideoStandard::Pal => PAL_PRESENTATION_HZ,
        VideoStandard::Ntsc => NTSC_PRESENTATION_HZ,
    }
}

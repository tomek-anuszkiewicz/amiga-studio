//! Discrete spindle and head motion in color clocks between connector events.

use crate::schedule::PhysicalAction;
use crate::{FloppyDrive, SPINDLE_STEPS_PER_SECOND};
use config::floppy_geometry::{nominal_turn_cck, TURNS_PER_SECOND};

const INDEX_STEPS: u32 = 2_000;
const SPINDLE_STEPS_PER_TURN: u32 = SPINDLE_STEPS_PER_SECOND / TURNS_PER_SECOND;
const SPIN_UP_MS: u32 = 500;
const COAST_DOWN_MS: u32 = 80;
// Twice the color-clock frequency makes both linear changes integral per CCK.
const SPINDLE_SPEED_SCALE: u32 = 2;
const ACCELERATION: u32 = SPINDLE_SPEED_SCALE * 1_000 / SPIN_UP_MS;
const DECELERATION: u32 = SPINDLE_SPEED_SCALE * 1_000 / COAST_DOWN_MS;

impl<Tracks> FloppyDrive<Tracks> {
    pub(super) fn nominal_spindle_speed(&self) -> u32 {
        self.motion.clock_hz * SPINDLE_SPEED_SCALE
    }

    pub(super) fn advance_head(&mut self, elapsed: u64) {
        let ticks = elapsed.min(u64::from(u32::MAX)) as u32;
        let travel = self.motion.head_travel.map_or(0, |(_, left)| left);
        if let Some((cylinder, left)) = self.motion.head_travel {
            if ticks >= left {
                self.cylinder = cylinder;
                self.motion.head_travel = None;
            } else {
                self.motion.head_travel = Some((cylinder, left - ticks));
            }
        }
        self.motion.settle_cck = self
            .motion
            .settle_cck
            .saturating_sub(ticks.saturating_sub(travel));
        self.motion.read_recovery_cck = self.motion.read_recovery_cck.saturating_sub(ticks);
    }

    /// Sum the speeds *after* each update on the linear part of the ramp.
    /// The accelerating tail at nominal speed adds whole angular ticks only.
    fn spindle_after(&self, ticks: u64) -> (u32, u32, u64) {
        let speed = u64::from(self.motion.spindle_speed);
        let full = u64::from(self.nominal_spindle_speed());
        let carry = u64::from(self.motion.spindle_fraction);
        if self.motor_on && speed == full {
            return (full as u32, carry as u32, ticks);
        }
        if speed == 0 && !(self.motor_on && (self.disk_inserted || self.motion.writing)) {
            return (0, carry as u32, 0);
        }
        let (end_speed, sum, nominal_ticks) = if self.motor_on {
            let increment = u64::from(ACCELERATION);
            let rising = ticks.min((full - speed) / increment);
            let sum = rising * speed + increment * rising * (rising + 1) / 2;
            let end = if rising < ticks {
                full
            } else {
                speed + increment * rising
            };
            (end, sum, ticks - rising)
        } else {
            let decrement = u64::from(DECELERATION);
            let falling = ticks.min(speed / decrement);
            let sum = falling * speed - decrement * falling * (falling + 1) / 2;
            (
                if ticks == falling {
                    speed - decrement * falling
                } else {
                    0
                },
                sum,
                0,
            )
        };
        let integrated = carry + sum;
        (
            end_speed as u32,
            (integrated % full) as u32,
            nominal_ticks + integrated / full,
        )
    }

    /// Advance mechanics between observable connector events.
    pub(super) fn advance_quiet(&mut self, elapsed: u64) {
        if elapsed == 0 || !self.connected {
            return;
        }
        self.advance_head(elapsed);
        let (speed, carry, ticks) = self.spindle_after(elapsed);
        self.motion.spindle_speed = speed;
        self.motion.spindle_fraction = carry;
        if ticks == 0 {
            return;
        }
        let hz = u64::from(self.motion.clock_hz);
        let turn = u64::from(nominal_turn_cck(self.motion.clock_hz));
        let circumference = hz * u64::from(SPINDLE_STEPS_PER_TURN);
        let old = u64::from(self.motion.rotation_bit) * hz + u64::from(self.motion.cell_phase);
        let angle = old + ticks % turn * u64::from(SPINDLE_STEPS_PER_SECOND);
        let wrapped = angle >= circumference || ticks >= turn;
        let angle = angle % circumference;
        self.motion.rotation_bit = (angle / hz) as u32;
        self.motion.cell_phase = (angle % hz) as u32;
        if self.motion.rotation_bit >= INDEX_STEPS {
            self.motion.index_window = false;
        } else if wrapped {
            self.motion.index_window = true;
        }
    }
}

impl FloppyDrive {
    /// First CCK that sweeps the requested distance. Search the bounded speed
    /// ramp only when a selected surface can produce an edge during it.
    fn clocks_for_distance(&self, distance: u32) -> u64 {
        let distance = u64::from(distance);
        if self.motor_on && self.motion.spindle_speed == self.nominal_spindle_speed() {
            return distance;
        }
        if self.motion.spindle_speed == 0 && !(self.motor_on && self.disk_inserted) {
            return u64::MAX;
        }
        let mut low = distance;
        let mut high = distance;
        let limit = u64::from(self.motion.clock_hz) + distance;
        while self.spindle_after(high).2 < distance {
            if high == limit {
                return u64::MAX;
            }
            low = high + 1;
            high = (2 * high).min(limit);
        }
        while low < high {
            let mid = low + (high - low) / 2;
            if self.spindle_after(mid).2 < distance {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        low
    }

    pub(super) fn next_event(&self, gate: bool) -> Option<(u64, PhysicalAction)> {
        if !self.connected {
            return None;
        }
        if self.motion.writing
            && (!gate
                || !self.selected
                || !self.disk_inserted
                || self.write_protected
                || self.motion.head_travel.is_some()
                || self.motion.settle_cck != 0)
        {
            return Some((1, PhysicalAction::EndWrite));
        }
        if !self.selected {
            return None;
        }
        if self.motor_on && self.disk_inserted && self.motion.spindle_speed == 0 {
            return Some((1, PhysicalAction::SpindleSpeed));
        }
        let travel = self.motion.head_travel.map_or(0, |(_, left)| left);
        let mut next = None;
        let mut consider = |ticks: u64, action| {
            if ticks != 0 && ticks != u64::MAX && next.is_none_or(|(first, _)| ticks < first) {
                next = Some((ticks, action));
            }
        };
        consider(u64::from(travel), PhysicalAction::HeadArrival);
        if !self.disk_inserted || !self.has_spindle_work() {
            return next;
        }
        let speed = self.motion.spindle_speed;
        if self.motor_on {
            let delta = self.nominal_spindle_speed() - speed;
            consider(
                u64::from(delta.div_ceil(ACCELERATION)),
                PhysicalAction::SpindleSpeed,
            );
        } else {
            consider(
                u64::from(speed.div_ceil(DECELERATION)),
                PhysicalAction::SpindleSpeed,
            );
        }
        let until_read = u64::from(travel) + u64::from(self.motion.settle_cck);
        if until_read != 0 {
            consider(until_read, PhysicalAction::HeadSettled);
        } else if gate && !self.write_protected {
            return Some((1, PhysicalAction::WriteSample));
        } else if !gate {
            consider(
                u64::from(self.motion.read_recovery_cck),
                PhysicalAction::ReadRecovery,
            );
        }
        let index_cell = if self.motion.index_window {
            INDEX_STEPS
        } else {
            SPINDLE_STEPS_PER_TURN
        };
        let angle = u64::from(index_cell - self.motion.rotation_bit)
            * u64::from(self.motion.clock_hz)
            - u64::from(self.motion.cell_phase);
        let index = angle.div_ceil(u64::from(SPINDLE_STEPS_PER_SECOND)) as u32;
        let read = (!gate && until_read == 0 && self.motion.read_recovery_cck == 0)
            .then(|| self.read_distance())
            .flatten();
        let (distance, action) = match read {
            Some(read) if read < index => (read, PhysicalAction::ReadSurface),
            _ => (index, PhysicalAction::IndexEdge),
        };
        consider(self.clocks_for_distance(distance), action);
        next
    }

    /// True when the disk sweeps one nominal-speed CCK of angular distance.
    fn advance_spindle(&mut self) -> bool {
        let full_speed = self.nominal_spindle_speed();
        if self.motor_on {
            if self.motion.spindle_speed == full_speed {
                return true;
            }
            self.motion.spindle_speed = (self.motion.spindle_speed + ACCELERATION).min(full_speed);
        } else {
            self.motion.spindle_speed = self.motion.spindle_speed.saturating_sub(DECELERATION);
        }
        self.motion.spindle_fraction += self.motion.spindle_speed;
        if self.motion.spindle_fraction >= full_speed {
            self.motion.spindle_fraction -= full_speed;
            true
        } else {
            false
        }
    }

    pub(super) fn advance_rotation(&mut self) -> bool {
        if !self.advance_spindle() {
            return false;
        }
        self.motion.cell_phase += SPINDLE_STEPS_PER_SECOND;
        if self.motion.cell_phase >= self.motion.clock_hz {
            self.motion.cell_phase -= self.motion.clock_hz;
            self.motion.rotation_bit += 1;
            if self.motion.rotation_bit == SPINDLE_STEPS_PER_TURN {
                self.motion.rotation_bit = 0;
                self.motion.index_window = true;
            } else if self.motion.rotation_bit == INDEX_STEPS {
                self.motion.index_window = false;
            }
        }
        true
    }
}

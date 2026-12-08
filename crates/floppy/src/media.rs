//! Magnetic surfaces, spindle motion and magnetic transitions.

use crate::FloppyDrive;
use serde::{Deserialize, Serialize};

/// 500,000 raw MFM cells/s at 300 RPM: 100,000 cells per revolution.
pub const RAW_CELL_HZ: u32 = 500_000;
const TRACK_BYTES: usize = 12_500;
pub const TRACK_BITS: u32 = (TRACK_BYTES * u8::BITS as usize) as u32;
const BIT_BYTE_MSB: u8 = 0x80;
const BLOCK_BYTES: usize = 16;
const WRITE_READ_RECOVERY_US: u32 = 1_200;

/// Untouched blocks store packed MFM cells.
/// A recorded block can locate a pulse at any of the 7 or 8 nominal CCK in a cell.
/// Both representations fit inline so opening the write gate never allocates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum TrackBlock {
    Encoded([u8; BLOCK_BYTES]),
    Recorded([[u8; 8]; BLOCK_BYTES]),
}

impl TrackBlock {
    fn transition(&self, byte: usize, bit: usize, cell_phase: u32) -> bool {
        match self {
            Self::Encoded(bytes) => {
                cell_phase < RAW_CELL_HZ && bytes[byte] & (BIT_BYTE_MSB >> bit) != 0
            }
            Self::Recorded(samples) => samples[byte][bit] & (1 << (cell_phase / RAW_CELL_HZ)) != 0,
        }
    }

    /// Returns true when a pulse between cell boundaries changes the block representation.
    fn record(&mut self, byte: usize, bit: usize, cell_phase: u32, transition: bool) -> bool {
        let sample = 1 << (cell_phase / RAW_CELL_HZ);
        match self {
            Self::Encoded(bytes) if sample == 1 => {
                let mask = BIT_BYTE_MSB >> bit;
                if transition {
                    bytes[byte] |= mask;
                } else {
                    bytes[byte] &= !mask;
                }
                false
            }
            Self::Encoded(_) if !transition => false,
            Self::Encoded(bytes) => {
                let mut samples = bytes.map(boundary_samples);
                samples[byte][bit] |= sample;
                *self = Self::Recorded(samples);
                true
            }
            Self::Recorded(samples) => {
                if transition {
                    samples[byte][bit] |= sample;
                } else {
                    samples[byte][bit] &= !sample;
                }
                false
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track(TrackEncoding);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum TrackEncoding {
    Encoded(Vec<TrackBlock>),
    Recorded(Vec<TrackBlock>),
    #[serde(rename = "ExtendedNominal")]
    DeclaredNominal(Vec<TrackBlock>),
    #[serde(rename = "ExtendedRaw")]
    VariableGrid {
        bits: u32,
        data: Vec<u8>,
        // Two bits per magnetic sample: zero uses the original raw bitstream.
        overrides: Vec<u16>,
    },
}

impl Track {
    /// Pulse slots in a nominal cell. Variable grids are read by angular tick.
    pub fn nominal_cell_samples(&self, cell: usize) -> Option<u8> {
        if cell >= TRACK_BITS as usize {
            return None;
        }
        let blocks = match &self.0 {
            TrackEncoding::Encoded(blocks)
            | TrackEncoding::Recorded(blocks)
            | TrackEncoding::DeclaredNominal(blocks) => blocks,
            TrackEncoding::VariableGrid { .. } => return None,
        };
        let byte = cell / 8;
        match blocks.get(byte / BLOCK_BYTES) {
            Some(TrackBlock::Encoded(bytes)) => Some(u8::from(
                bytes[byte % BLOCK_BYTES] & (BIT_BYTE_MSB >> (cell % 8)) != 0,
            )),
            Some(TrackBlock::Recorded(samples)) => Some(samples[byte % BLOCK_BYTES][cell % 8]),
            None => None,
        }
    }

    /// Pack a fixed grid of 100,000 magnetic cells, most significant bit first.
    pub fn from_nominal_cells(data: &[u8]) -> Result<Self, String> {
        if data.len() != TRACK_BYTES {
            return Err(format!("Expected {TRACK_BYTES} bytes of nominal cells"));
        }
        Ok(Self(TrackEncoding::Encoded(encoded_blocks(data))))
    }

    /// Prepare one packed revolution on its declared angular grid.
    pub fn from_packed_revolution(bits: u32, data: Vec<u8>) -> Result<Self, String> {
        if bits == 0 || data.len() != bits.div_ceil(8) as usize {
            return Err("Packed revolution length does not match the declared cell count".into());
        }
        if bits == TRACK_BITS {
            Ok(Self(TrackEncoding::DeclaredNominal(encoded_blocks(&data))))
        } else {
            Ok(Self(TrackEncoding::VariableGrid {
                bits,
                data,
                overrides: vec![0; TRACK_BITS as usize],
            }))
        }
    }

    /// Read one angular sample at the drive clock, counting from INDEX.
    pub fn pulse_at(&self, tick: u32, clock_hz: u32) -> bool {
        let (cell, phase) = cell_at_tick(tick, clock_hz);
        self.transition(cell, phase, clock_hz)
    }

    pub(super) fn impulse_positions(&self, clock_hz: u32) -> Vec<u32> {
        if matches!(self.0, TrackEncoding::VariableGrid { .. }) {
            return (0..nominal_turn_cck(clock_hz))
                .filter(|&tick| self.pulse_at(tick, clock_hz))
                .collect();
        }

        let mut positions = Vec::new();
        if self.pulse_at(0, clock_hz) {
            positions.push(0);
        }
        for cell in 0..TRACK_BITS {
            let samples = self.nominal_cell_samples(cell as usize).unwrap_or_default();
            if samples == 0 {
                continue;
            }
            // A trailing boundary is sampled on the first CCK at or past it.
            let first = u64::from(cell) * u64::from(clock_hz);
            let end = (first + u64::from(clock_hz)).div_ceil(u64::from(RAW_CELL_HZ)) as u32;
            let start = first.div_ceil(u64::from(RAW_CELL_HZ)) as u32;
            let mut inside = samples & !1;
            while inside != 0 {
                let tick = start + inside.trailing_zeros();
                if tick < end {
                    positions.push(tick);
                }
                inside &= inside - 1;
            }
            if samples & 1 != 0 && cell + 1 < TRACK_BITS {
                positions.push(end);
            }
        }
        positions
    }

    pub(super) fn transition(&self, rotation_bit: u32, cell_phase: u32, clock_hz: u32) -> bool {
        let blocks = match &self.0 {
            TrackEncoding::Encoded(_) if cell_phase >= RAW_CELL_HZ => return false,
            TrackEncoding::Encoded(blocks)
            | TrackEncoding::Recorded(blocks)
            | TrackEncoding::DeclaredNominal(blocks) => blocks,
            TrackEncoding::VariableGrid {
                bits,
                data,
                overrides,
            } => {
                let cell = magnetic_cell(rotation_bit, cell_phase);
                let shift = 2 * (cell_phase / RAW_CELL_HZ);
                match (overrides[cell] >> shift) & 3 {
                    1 => return false,
                    2 => return true,
                    _ => {}
                }
                let tick = angular_tick(rotation_bit, cell_phase, clock_hz);
                let lap = nominal_turn_cck(clock_hz);
                let crossed = u64::from(tick) * u64::from(*bits);
                // One physical sample covers the interval ending at this angle.
                if crossed % u64::from(lap) >= u64::from(*bits) {
                    return false;
                }
                let boundary = (crossed / u64::from(lap)) as u32;
                let bit = if boundary == 0 {
                    *bits - 1
                } else {
                    boundary - 1
                };
                return data[bit as usize / 8] & (BIT_BYTE_MSB >> (bit % 8)) != 0;
            }
        };
        let cell = magnetic_cell(rotation_bit, cell_phase);
        let byte = cell / 8;
        blocks
            .get(byte / BLOCK_BYTES)
            .is_some_and(|block| block.transition(byte % BLOCK_BYTES, cell % 8, cell_phase))
    }

    pub(super) fn record(&mut self, rotation_bit: u32, cell_phase: u32, pulse: bool) {
        let blocks = match &mut self.0 {
            TrackEncoding::Encoded(blocks)
            | TrackEncoding::Recorded(blocks)
            | TrackEncoding::DeclaredNominal(blocks) => blocks,
            TrackEncoding::VariableGrid { overrides, .. } => {
                let cell = magnetic_cell(rotation_bit, cell_phase);
                let shift = 2 * (cell_phase / RAW_CELL_HZ);
                let sample = if pulse { 2 } else { 1 };
                overrides[cell] = (overrides[cell] & !(3 << shift)) | (sample << shift);
                return;
            }
        };
        let cell = magnetic_cell(rotation_bit, cell_phase);
        let byte = cell / 8;
        let Some(block) = blocks.get_mut(byte / BLOCK_BYTES) else {
            return;
        };
        if block.record(byte % BLOCK_BYTES, cell % 8, cell_phase, pulse) {
            if let TrackEncoding::Encoded(blocks) = &mut self.0 {
                self.0 = TrackEncoding::Recorded(core::mem::take(blocks));
            }
        }
    }
}

// Both configured clock frequencies are divisible by the nominal revolutions
// per second. Each angular sample takes one CCK at nominal speed.
pub const fn nominal_turn_cck(clock_hz: u32) -> u32 {
    clock_hz / (RAW_CELL_HZ / TRACK_BITS)
}

pub fn angular_tick(rotation_bit: u32, phase: u32, clock_hz: u32) -> u32 {
    ((u64::from(rotation_bit) * u64::from(clock_hz) + u64::from(phase)) / u64::from(RAW_CELL_HZ))
        as u32
}

pub fn cell_at_tick(tick: u32, clock_hz: u32) -> (u32, u32) {
    let angle = u64::from(tick) * u64::from(RAW_CELL_HZ);
    (
        (angle / u64::from(clock_hz)) as u32,
        (angle % u64::from(clock_hz)) as u32,
    )
}

fn magnetic_cell(rotation_bit: u32, cell_phase: u32) -> usize {
    // Slot zero is the trailing boundary of the cell just passed.
    let cell = if cell_phase >= RAW_CELL_HZ {
        rotation_bit
    } else if rotation_bit == 0 {
        TRACK_BITS - 1
    } else {
        rotation_bit - 1
    };
    cell as usize
}

fn boundary_samples(byte: u8) -> [u8; 8] {
    core::array::from_fn(|bit| u8::from(byte & (BIT_BYTE_MSB >> bit) != 0))
}

fn encoded_blocks(bytes: &[u8]) -> Vec<TrackBlock> {
    bytes
        .chunks(BLOCK_BYTES)
        .map(|chunk| {
            // The last block ends at the track boundary; its padding is never read.
            let mut block = [0; BLOCK_BYTES];
            block[..chunk.len()].copy_from_slice(chunk);
            TrackBlock::Encoded(block)
        })
        .collect()
}

impl FloppyDrive {
    /// Nominal-speed angular ticks to the next possible transition. Packed
    /// tracks can skip the remaining zero bits within the current byte.
    pub(super) fn read_distance(&self) -> Option<u32> {
        let surface = usize::from(self.cylinder) * usize::from(crate::HEADS_PER_DISK)
            + usize::from(self.side);
        let track = self.track_data.as_ref()?.get(surface)?;
        let cell = self.motion.rotation_bit as usize;
        let blocks = match &track.0 {
            TrackEncoding::Encoded(blocks)
            | TrackEncoding::DeclaredNominal(blocks)
            | TrackEncoding::Recorded(blocks) => blocks,
            TrackEncoding::VariableGrid {
                bits,
                data,
                overrides,
            } => {
                // Up to and including its trailing boundary, the head is over
                // this nominal cell's eight possible recorded positions.
                let cell_left =
                    (self.motion.clock_hz - self.motion.cell_phase).div_ceil(RAW_CELL_HZ);
                if overrides[cell] != 0 {
                    return Some(1);
                }
                let lap = u64::from(nominal_turn_cck(self.motion.clock_hz));
                let tick = u64::from(angular_tick(
                    self.motion.rotation_bit,
                    self.motion.cell_phase,
                    self.motion.clock_hz,
                ));
                let raw = tick * u64::from(*bits) / lap;
                let byte = data[raw as usize / 8] << (raw % 8);
                let count = (u64::from(byte.leading_zeros()) + 1)
                    .min(8 - raw % 8)
                    .min(u64::from(*bits) - raw);
                let boundary = ((raw + count) * lap).div_ceil(u64::from(*bits));
                return Some(cell_left.min((boundary - tick) as u32));
            }
        };
        let Some(TrackBlock::Encoded(bytes)) = blocks.get((cell / 8) / BLOCK_BYTES) else {
            return Some(1);
        };
        // Each packed bit can pulse only at its trailing boundary.
        let left = 8 - cell % 8;
        let bits = bytes[(cell / 8) % BLOCK_BYTES] << (cell % 8);
        let cells = (bits.leading_zeros() as usize + 1).min(left) as u32;
        Some((cells * self.motion.clock_hz - self.motion.cell_phase).div_ceil(RAW_CELL_HZ))
    }

    #[inline]
    pub(super) fn step_media(
        &mut self,
        pins: &crate::FloppyPins,
        recording: &mut crate::Recording,
        index_in_controller: usize,
        active: &mut bool,
    ) -> (bool, bool) {
        self.advance_head(1);
        if !self.has_spindle_work() {
            return (false, false);
        }
        let advanced = self.advance_rotation();
        let readable_surface =
            self.selected && self.disk_inserted && self.motion.spindle_speed != 0;
        // Rotation continues even when no selected medium can drive the connector.
        if !readable_surface && !self.motion.writing {
            return (false, false);
        }
        self.step_media_io(
            advanced,
            readable_surface,
            pins,
            recording,
            index_in_controller,
            active,
        )
    }

    #[inline(never)]
    fn step_media_io(
        &mut self,
        advanced: bool,
        readable: bool,
        pins: &crate::FloppyPins,
        recording: &mut crate::Recording,
        index_in_controller: usize,
        active: &mut bool,
    ) -> (bool, bool) {
        let gate = !pins.write_enable_high;
        let pulse = !pins.write_data_high;
        let index = readable && self.motion.index_window;
        let accessible =
            readable && self.motion.settle_cck == 0 && self.motion.head_travel.is_none();
        let writing = accessible && gate && !self.write_protected;
        let mut observer = if writing || self.motion.writing {
            recording.observer()
        } else {
            None
        };
        if let Some(observer) = observer.as_deref_mut() {
            observer.finish_if_head_changed(index_in_controller, self, writing);
        }
        if self.motion.writing != writing {
            if !writing {
                self.motion.read_recovery_cck = self
                    .motion
                    .read_recovery_cck
                    .max(self.delay_us(WRITE_READ_RECOVERY_US));
            }
            self.motion.writing = writing;
        }
        if !accessible || !(advanced || (writing && pulse)) {
            return (false, index);
        }
        if !writing && (gate || self.motion.read_recovery_cck != 0) {
            return (false, index);
        }

        let surface = usize::from(self.cylinder) * usize::from(crate::HEADS_PER_DISK)
            + usize::from(self.side);
        let Some(track) = self
            .track_data
            .as_mut()
            .and_then(|tracks| tracks.get_mut(surface))
        else {
            return (false, index);
        };
        if writing {
            if let Some(observer) = observer {
                let motion = &self.motion;
                let tick = angular_tick(motion.rotation_bit, motion.cell_phase, motion.clock_hz);
                let before =
                    track.transition(motion.rotation_bit, motion.cell_phase, motion.clock_hz);
                observer.sample(
                    index_in_controller,
                    surface,
                    nominal_turn_cck(motion.clock_hz),
                    tick,
                    before,
                    pulse,
                );
            }
            track.record(self.motion.rotation_bit, self.motion.cell_phase, pulse);
            *active = true;
            (false, index)
        } else {
            (
                track.transition(
                    self.motion.rotation_bit,
                    self.motion.cell_phase,
                    self.motion.clock_hz,
                ),
                index,
            )
        }
    }
}

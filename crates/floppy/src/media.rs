//! Magnetic surfaces, DD sector preparation, spindle motion and magnetic transitions.

use crate::{FloppyDrive, SECTORS_PER_TRACK, SECTOR_DATA_BYTES};
use serde::{Deserialize, Serialize};

/// 500,000 raw MFM cells/s at 300 RPM: 100,000 cells per revolution.
pub(super) const RAW_CELL_HZ: u32 = 500_000;
const TRACK_BYTES: usize = 12_500;
pub(super) const TRACK_BITS: u32 = (TRACK_BYTES * u8::BITS as usize) as u32;
const SECTOR_TRACK_BYTES: usize = SECTORS_PER_TRACK * SECTOR_DATA_BYTES;
const BIT_BYTE_MSB: u8 = 0x80;
const INDEX_CELLS: u32 = 2_000;
const BLOCK_BYTES: usize = 16;
const SPIN_UP_MS: u32 = 500;
const COAST_DOWN_MS: u32 = 80;
const WRITE_READ_RECOVERY_US: u32 = 1_200;
// Twice the color-clock frequency makes both linear speed changes integral per CCK.
const SPINDLE_SPEED_SCALE: u32 = 2;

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
    ExtendedNominal(Vec<TrackBlock>),
    ExtendedRaw {
        bits: u32,
        data: Vec<u8>,
        // Two bits per magnetic sample: zero uses the original raw bitstream.
        overrides: Vec<u16>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapshotFormat {
    Encoded(usize),
    Recorded(usize),
    ExtendedNominal(usize),
    ExtendedRaw(u32),
}

/// Reusable storage for the exact track at closure, independent of subsequent writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TrackSnapshot {
    format: SnapshotFormat,
    words: Box<[u16]>,
}

impl TrackSnapshot {
    const BLOCK_WORDS: usize = 1 + BLOCK_BYTES * 8;
    const NOMINAL_WORDS: usize = TRACK_BYTES.div_ceil(BLOCK_BYTES) * Self::BLOCK_WORDS;
    const RAW_WORDS: usize = TRACK_BITS as usize + crate::image::MAX_DD_BYTES.div_ceil(2);

    pub(super) fn new() -> Self {
        Self {
            format: SnapshotFormat::Encoded(0),
            words: vec![0; Self::NOMINAL_WORDS.max(Self::RAW_WORDS)].into_boxed_slice(),
        }
    }

    pub(super) fn capture(&mut self, track: &Track) {
        let blocks = match &track.0 {
            TrackEncoding::Encoded(blocks) => {
                self.format = SnapshotFormat::Encoded(blocks.len());
                blocks
            }
            TrackEncoding::Recorded(blocks) => {
                self.format = SnapshotFormat::Recorded(blocks.len());
                blocks
            }
            TrackEncoding::ExtendedNominal(blocks) => {
                self.format = SnapshotFormat::ExtendedNominal(blocks.len());
                blocks
            }
            TrackEncoding::ExtendedRaw {
                bits,
                data,
                overrides,
            } => {
                self.format = SnapshotFormat::ExtendedRaw(*bits);
                let (angular, raw) = self.words.split_at_mut(TRACK_BITS as usize);
                angular.copy_from_slice(overrides);
                for (word, bytes) in raw.iter_mut().zip(data.chunks(2)) {
                    *word = u16::from_le_bytes([bytes[0], bytes.get(1).copied().unwrap_or(0)]);
                }
                return;
            }
        };
        for (out, block) in self.words.chunks_exact_mut(Self::BLOCK_WORDS).zip(blocks) {
            let (tag, samples) = out.split_at_mut(1);
            match block {
                TrackBlock::Encoded(bytes) => {
                    tag[0] = 0;
                    for (word, &byte) in samples.iter_mut().zip(bytes) {
                        *word = u16::from(byte);
                    }
                }
                TrackBlock::Recorded(bytes) => {
                    tag[0] = 1;
                    for (word, &byte) in samples.iter_mut().zip(bytes.as_flattened()) {
                        *word = u16::from(byte);
                    }
                }
            }
        }
    }

    pub(super) fn to_track(&self) -> Track {
        let blocks = |count| {
            self.words
                .chunks_exact(Self::BLOCK_WORDS)
                .take(count)
                .map(|block| {
                    if block[0] == 0 {
                        TrackBlock::Encoded(core::array::from_fn(|i| block[i + 1] as u8))
                    } else {
                        TrackBlock::Recorded(core::array::from_fn(|byte| {
                            core::array::from_fn(|bit| block[1 + byte * 8 + bit] as u8)
                        }))
                    }
                })
                .collect()
        };
        Track(match self.format {
            SnapshotFormat::Encoded(count) => TrackEncoding::Encoded(blocks(count)),
            SnapshotFormat::Recorded(count) => TrackEncoding::Recorded(blocks(count)),
            SnapshotFormat::ExtendedNominal(count) => TrackEncoding::ExtendedNominal(blocks(count)),
            SnapshotFormat::ExtendedRaw(bits) => {
                let (angular, raw) = self.words.split_at(TRACK_BITS as usize);
                TrackEncoding::ExtendedRaw {
                    bits,
                    data: raw
                        .iter()
                        .flat_map(|word| word.to_le_bytes())
                        .take(bits.div_ceil(8) as usize)
                        .collect(),
                    overrides: angular.to_vec(),
                }
            }
        })
    }
}

impl Track {
    /// Angular positions with a magnetic transition in this nominal cell.
    pub(super) fn samples(&self, cell: usize) -> u8 {
        let blocks = match &self.0 {
            TrackEncoding::Encoded(blocks)
            | TrackEncoding::Recorded(blocks)
            | TrackEncoding::ExtendedNominal(blocks) => blocks,
            TrackEncoding::ExtendedRaw { .. } => return 0,
        };
        let byte = cell / 8;
        match blocks.get(byte / BLOCK_BYTES) {
            Some(TrackBlock::Encoded(bytes)) => {
                u8::from(bytes[byte % BLOCK_BYTES] & (BIT_BYTE_MSB >> (cell % 8)) != 0)
            }
            Some(TrackBlock::Recorded(samples)) => samples[byte % BLOCK_BYTES][cell % 8],
            None => 0,
        }
    }

    pub(super) fn extended(bits: u32, data: Vec<u8>) -> Self {
        if bits == TRACK_BITS {
            Self(TrackEncoding::ExtendedNominal(encoded_blocks(&data)))
        } else {
            Self(TrackEncoding::ExtendedRaw {
                bits,
                data,
                overrides: vec![0; TRACK_BITS as usize],
            })
        }
    }

    pub(super) fn extended_bit_count(&self) -> Option<u32> {
        match self.0 {
            TrackEncoding::ExtendedNominal(_) => Some(TRACK_BITS),
            TrackEncoding::ExtendedRaw { bits, .. } => Some(bits),
            _ => None,
        }
    }

    pub(super) fn transition(&self, rotation_bit: u32, cell_phase: u32, clock_hz: u32) -> bool {
        let blocks = match &self.0 {
            TrackEncoding::Encoded(_) if cell_phase >= RAW_CELL_HZ => return false,
            TrackEncoding::Encoded(blocks)
            | TrackEncoding::Recorded(blocks)
            | TrackEncoding::ExtendedNominal(blocks) => blocks,
            TrackEncoding::ExtendedRaw {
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
                let lap = clock_hz / 5;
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
            | TrackEncoding::ExtendedNominal(blocks) => blocks,
            TrackEncoding::ExtendedRaw { overrides, .. } => {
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

// Both configured clock frequencies are divisible by five. Integrating one
// nominal CCK therefore visits each of these angular samples once per turn.
pub(super) fn angular_tick(rotation_bit: u32, phase: u32, clock_hz: u32) -> u32 {
    ((u64::from(rotation_bit) * u64::from(clock_hz) + u64::from(phase)) / u64::from(RAW_CELL_HZ))
        as u32
}

pub(super) fn cell_at_tick(tick: u32, clock_hz: u32) -> (u32, u32) {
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

/// Prepare all surfaces at insertion, so selecting/seeking never allocates.
pub fn encode_disk(data: &[u8]) -> Vec<Track> {
    data.chunks_exact(SECTOR_TRACK_BYTES)
        .enumerate()
        .map(|(track, source)| {
            Track(TrackEncoding::Encoded(encoded_blocks(
                &encode_sector_bytes(track as u8, source),
            )))
        })
        .collect()
}

pub(super) fn encode_sector_bytes(track: u8, source: &[u8]) -> Vec<u8> {
    let mut destination = vec![crate::mfm::MFM_GAP_BYTE; TRACK_BYTES];
    for (sector, payload) in source.chunks_exact(SECTOR_DATA_BYTES).enumerate() {
        let mut bytes = [0; SECTOR_DATA_BYTES];
        bytes.copy_from_slice(payload);
        let encoded = crate::mfm::encode_amiga_sector(track, sector as u8, &bytes);
        let offset = sector * encoded.len();
        destination[offset..offset + encoded.len()].copy_from_slice(&encoded);
        // Correct the first clock of the following preamble/gap at the join.
        if encoded[encoded.len() - 1] & crate::mfm::BIT_MFM_DATA_LSB != 0 {
            destination[offset + encoded.len()] &= !BIT_BYTE_MSB;
        }
        if offset != 0 && destination[offset - 1] & crate::mfm::BIT_MFM_DATA_LSB != 0 {
            destination[offset] &= !BIT_BYTE_MSB;
        }
    }
    destination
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
    pub(super) fn nominal_spindle_speed(&self) -> u32 {
        self.motion.clock_hz * SPINDLE_SPEED_SCALE
    }

    /// True when the disk sweeps one nominal-speed CCK of angular distance.
    fn advance_spindle(&mut self) -> bool {
        let full_speed = self.nominal_spindle_speed();
        if self.motor_on {
            if self.motion.spindle_speed == full_speed {
                return true;
            }
            self.motion.spindle_speed = (self.motion.spindle_speed
                + SPINDLE_SPEED_SCALE * 1_000 / SPIN_UP_MS)
                .min(full_speed);
        } else {
            self.motion.spindle_speed = self
                .motion
                .spindle_speed
                .saturating_sub(SPINDLE_SPEED_SCALE * 1_000 / COAST_DOWN_MS);
        }
        self.motion.spindle_fraction += self.motion.spindle_speed;
        if self.motion.spindle_fraction >= full_speed {
            self.motion.spindle_fraction -= full_speed;
            true
        } else {
            false
        }
    }

    pub(super) fn step_rotation(
        &mut self,
        gate: bool,
        pulse: bool,
        mut observer: Option<&mut crate::RecordingObserver>,
        index_in_controller: usize,
    ) -> (bool, bool) {
        let advanced = self.advance_spindle();
        if advanced {
            self.motion.cell_phase += RAW_CELL_HZ;
            if self.motion.cell_phase >= self.motion.clock_hz {
                self.motion.cell_phase -= self.motion.clock_hz;
                self.motion.rotation_bit += 1;
                if self.motion.rotation_bit == TRACK_BITS {
                    self.motion.rotation_bit = 0;
                    self.motion.index_window = true;
                } else if self.motion.rotation_bit == INDEX_CELLS {
                    self.motion.index_window = false;
                }
            }
        }

        let readable_surface =
            self.selected && self.disk_inserted && self.motion.spindle_speed != 0;
        let index = readable_surface && self.motion.index_window;
        let accessible =
            readable_surface && self.motion.settle_cck == 0 && self.motion.head_travel.is_none();
        let writing = accessible && gate && !self.write_protected;
        if writing || self.motion.writing {
            if let Some(observer) = observer.as_deref_mut() {
                observer.finish_if_head_changed(index_in_controller, self, writing);
            }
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
                    motion.clock_hz / 5,
                    tick,
                    before,
                    pulse,
                );
            }
            track.record(self.motion.rotation_bit, self.motion.cell_phase, pulse);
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

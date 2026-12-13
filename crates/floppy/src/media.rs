//! Packed magnetic surfaces and exact transition positions.

use crate::{FloppyDrive, TURNS_PER_SECOND};
use config::VideoStandard;
use serde::{Deserialize, Serialize};

pub const WRITE_CELL_CCK: u32 = 7;

const WRITE_READ_RECOVERY_US: u32 = 1_200;
const BIT_BYTE_MSB: u8 = 0x80;

pub const fn nominal_turn_cck(clock_hz: u32) -> u32 {
    clock_hz / TURNS_PER_SECOND
}

pub const fn seven_cck_bit_count(clock_hz: u32) -> u32 {
    nominal_turn_cck(clock_hz) / WRITE_CELL_CCK
}

pub const fn packed_bytes(bits: u32) -> usize {
    bits.div_ceil(u8::BITS) as usize
}

pub fn get_bit(bytes: &[u8], bit: u32) -> bool {
    bytes[(bit / u8::BITS) as usize] & (BIT_BYTE_MSB >> (bit % u8::BITS)) != 0
}

pub fn set_bit(bytes: &mut [u8], bit: u32, value: bool) {
    let byte = &mut bytes[(bit / u8::BITS) as usize];
    let mask = BIT_BYTE_MSB >> (bit % u8::BITS);
    *byte = (*byte & !mask) | if value { mask } else { 0 };
}

fn next_bit(bytes: &[u8], first: u32, end: u32) -> Option<u32> {
    if first >= end {
        return None;
    }
    let byte = first / u8::BITS;
    let first_byte = bytes[byte as usize] & (u8::MAX >> (first % u8::BITS));
    let found = if first_byte != 0 {
        byte * u8::BITS + first_byte.leading_zeros()
    } else {
        let start = (byte + 1) as usize;
        let (offset, value) = bytes[start..packed_bytes(end)]
            .iter()
            .enumerate()
            .find(|(_, value)| **value != 0)?;
        (start + offset) as u32 * u8::BITS + value.leading_zeros()
    };
    (found < end).then_some(found)
}

fn set_bits(data: &[u8], end: u32) -> impl Iterator<Item = u32> + '_ {
    let mut next = 0;
    core::iter::from_fn(move || {
        let bit = next_bit(data, next, end)?;
        next = bit + 1;
        Some(bit)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackTiming {
    Silent,
    Uniform,
    SevenCck { clock_hz: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Track(TrackEncoding);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum TrackEncoding {
    Silent,
    Uniform {
        bits: u32,
        data: Box<[u8]>,
    },
    SevenCck {
        clock_hz: u32,
        data: Box<[u8]>,
        exceptions: Option<Box<[u8]>>,
    },
}

impl<'de> Deserialize<'de> for Track {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let encoded = TrackEncoding::deserialize(decoder)?;
        let valid = match &encoded {
            TrackEncoding::Silent => true,
            TrackEncoding::Uniform { bits, data } => {
                *bits != 0 && data.len() == packed_bytes(*bits)
            }
            TrackEncoding::SevenCck {
                clock_hz,
                data,
                exceptions,
            } => {
                let grid = SevenCckGrid::new(*clock_hz);
                supported_clock(*clock_hz)
                    && data.len() == packed_bytes(grid.cells)
                    && exceptions
                        .as_ref()
                        .is_none_or(|bytes| bytes.len() == packed_bytes(grid.turn - grid.cells))
            }
        };
        if !valid {
            return Err(serde::de::Error::custom("Invalid packed track dimensions"));
        }
        Ok(Self(encoded))
    }
}

fn supported_clock(clock_hz: u32) -> bool {
    [VideoStandard::Pal, VideoStandard::Ntsc]
        .into_iter()
        .any(|video| video.color_clock_hz() == clock_hz)
}

#[derive(Clone, Copy, Debug)]
struct SevenCckGrid {
    turn: u32,
    cells: u32,
    // Splitting the remainder around INDEX keeps the splice centered.
    phase: u32,
}

impl SevenCckGrid {
    pub(super) const fn new(clock_hz: u32) -> Self {
        let turn = nominal_turn_cck(clock_hz);
        Self {
            turn,
            cells: seven_cck_bit_count(clock_hz),
            phase: (turn % WRITE_CELL_CCK) / 2,
        }
    }

    fn boundary(self, bit: u32) -> u32 {
        self.phase + WRITE_CELL_CCK * (bit + 1)
    }

    fn cells_before(self, tick: u32) -> u32 {
        (tick.saturating_sub(self.phase + 1) / WRITE_CELL_CCK).min(self.cells)
    }

    fn position(self, tick: u32) -> Result<u32, u32> {
        let before = self.cells_before(tick);
        if before < self.cells && self.boundary(before) == tick {
            Ok(before)
        } else {
            Err(tick - before)
        }
    }

    fn exceptional_tick(self, bit: u32) -> u32 {
        let first = self.boundary(0);
        if bit < first {
            return bit;
        }
        let skipped = ((bit - first) / (WRITE_CELL_CCK - 1) + 1).min(self.cells);
        bit + skipped
    }
}

impl Track {
    pub const fn silent() -> Self {
        Self(TrackEncoding::Silent)
    }

    pub fn from_seven_cck_cells(clock_hz: u32, data: Vec<u8>) -> Result<Self, String> {
        let cells = seven_cck_bit_count(clock_hz);
        if !supported_clock(clock_hz) || data.len() != packed_bytes(cells) {
            return Err("Packed track length does not match the seven-CCK grid".into());
        }
        Ok(Self(TrackEncoding::SevenCck {
            clock_hz,
            data: data.into_boxed_slice(),
            exceptions: None,
        }))
    }

    /// Prepare one packed turn with uniform angular spacing, including at INDEX.
    pub fn from_packed_revolution(bits: u32, data: Vec<u8>) -> Result<Self, String> {
        if bits == 0 || data.len() != packed_bytes(bits) {
            return Err("Packed revolution length does not match the declared cell count".into());
        }
        Ok(Self(TrackEncoding::Uniform {
            bits,
            data: data.into_boxed_slice(),
        }))
    }

    pub fn timing(&self) -> TrackTiming {
        match self.0 {
            TrackEncoding::Silent => TrackTiming::Silent,
            TrackEncoding::Uniform { .. } => TrackTiming::Uniform,
            TrackEncoding::SevenCck { clock_hz, .. } => TrackTiming::SevenCck { clock_hz },
        }
    }

    /// Move mounted sector pulses into the receiving drive's storage geometry.
    pub(super) fn prepare_for_clock(&mut self, clock_hz: u32) {
        let TrackEncoding::SevenCck {
            clock_hz: source_clock,
            data,
            exceptions,
        } = &self.0
        else {
            return;
        };
        if *source_clock == clock_hz {
            return;
        }

        let source = SevenCckGrid::new(*source_clock);
        let receiving = SevenCckGrid::new(clock_hz);
        let regular = set_bits(data, source.cells).map(|bit| source.boundary(bit));
        let exceptional = exceptions
            .iter()
            .flat_map(|bytes| set_bits(bytes, source.turn - source.cells))
            .map(|bit| source.exceptional_tick(bit));
        let mut data = empty_bits(receiving.cells);
        let mut exceptions = None;
        // Keep the pulses already reachable between INDEX edges at this drive clock.
        for tick in regular
            .chain(exceptional)
            .filter(|&tick| tick < receiving.turn)
        {
            match receiving.position(tick) {
                Ok(bit) => set_bit(&mut data, bit, true),
                Err(bit) => {
                    let bytes = exceptions
                        .get_or_insert_with(|| empty_bits(receiving.turn - receiving.cells));
                    set_bit(bytes, bit, true);
                }
            }
        }
        self.0 = TrackEncoding::SevenCck {
            clock_hz,
            data,
            exceptions,
        };
    }

    /// The meaningful bit count and packed magnetic cells, most significant bit first.
    pub fn packed_cells(&self) -> Option<(u32, &[u8])> {
        match &self.0 {
            TrackEncoding::Silent => None,
            TrackEncoding::Uniform { bits, data } => Some((*bits, data)),
            TrackEncoding::SevenCck { clock_hz, data, .. } => {
                Some((seven_cck_bit_count(*clock_hz), data))
            }
        }
    }

    /// Reserved bytes for the packed cells and any off-grid positions.
    pub fn magnetic_storage_bytes(&self) -> (usize, usize) {
        match &self.0 {
            TrackEncoding::Silent => (0, 0),
            TrackEncoding::Uniform { data, .. } => (data.len(), 0),
            TrackEncoding::SevenCck {
                data, exceptions, ..
            } => (
                data.len(),
                exceptions.as_ref().map_or(0, |bytes| bytes.len()),
            ),
        }
    }

    /// Ordered, exact angular positions for pulses outside the seven-CCK grid.
    pub fn exceptional_positions(&self) -> Vec<u32> {
        match &self.0 {
            TrackEncoding::SevenCck {
                clock_hz,
                exceptions: Some(bytes),
                ..
            } => {
                let grid = SevenCckGrid::new(*clock_hz);
                set_bits(bytes, grid.turn - grid.cells)
                    .map(|bit| grid.exceptional_tick(bit))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Read one angular sample at the drive clock, counting from INDEX.
    pub fn pulse_at(&self, tick: u32, clock_hz: u32) -> bool {
        let turn = nominal_turn_cck(clock_hz);
        if tick >= turn {
            return false;
        }
        match &self.0 {
            TrackEncoding::Silent => false,
            TrackEncoding::Uniform { bits, data } => {
                // All declared boundaries crossed in this CCK share one connector level.
                let end_tick = if tick == 0 { turn } else { tick };
                let before = uniform_bits_at(end_tick - 1, *bits, turn);
                let after = uniform_bits_at(end_tick, *bits, turn);
                next_bit(data, before, after).is_some()
            }
            TrackEncoding::SevenCck {
                clock_hz,
                data,
                exceptions,
            } => {
                let grid = SevenCckGrid::new(*clock_hz);
                match grid.position(tick) {
                    Ok(bit) => get_bit(data, bit),
                    Err(bit) => exceptions.as_ref().is_some_and(|bytes| get_bit(bytes, bit)),
                }
            }
        }
    }

    /// Ordered angular CCK samples over one nominal-speed turn, starting at INDEX.
    pub fn impulse_positions(&self, clock_hz: u32) -> Vec<u32> {
        let mut positions = match &self.0 {
            TrackEncoding::Silent => return Vec::new(),
            TrackEncoding::Uniform { bits, data } => {
                let turn = nominal_turn_cck(clock_hz);
                set_bits(data, *bits)
                    .map(|bit| uniform_boundary(bit, *bits, turn) % turn)
                    .collect()
            }
            TrackEncoding::SevenCck { clock_hz, data, .. } => {
                let grid = SevenCckGrid::new(*clock_hz);
                let mut positions = self.exceptional_positions();
                positions.extend(set_bits(data, grid.cells).map(|bit| grid.boundary(bit)));
                positions
            }
        };
        positions.sort_unstable();
        positions.dedup();
        positions
    }

    /// First pulse strictly after this angle, up to the end of the turn.
    fn read_distance(&self, tick: u32, clock_hz: u32) -> Option<u32> {
        match &self.0 {
            TrackEncoding::Silent => None,
            TrackEncoding::Uniform { bits, data } => {
                let turn = nominal_turn_cck(clock_hz);
                let bit = next_bit(data, uniform_bits_at(tick, *bits, turn), *bits)?;
                Some(uniform_boundary(bit, *bits, turn) - tick)
            }
            TrackEncoding::SevenCck {
                clock_hz,
                data,
                exceptions,
            } => {
                let grid = SevenCckGrid::new(*clock_hz);
                let at = tick + 1;
                let before = grid.cells_before(at);
                let regular =
                    next_bit(data, before, grid.cells).map_or(grid.turn, |bit| grid.boundary(bit));
                let exceptional = exceptions.as_ref().and_then(|bytes| {
                    let end = regular - grid.cells_before(regular);
                    next_bit(bytes, at - before, end).map(|bit| grid.exceptional_tick(bit))
                });
                let next = exceptional.unwrap_or(regular);
                (next < grid.turn).then_some(next - tick)
            }
        }
    }

    /// Normalize before the first accepted write, moving the old allocation off-clock.
    pub(super) fn normalize(&mut self, clock_hz: u32, spare: &mut TrackSpare) -> bool {
        if matches!(self.0, TrackEncoding::SevenCck { .. }) {
            return false;
        }
        let mut cells = take_reserved(&mut spare.cells);
        let normalized = matches!(self.0, TrackEncoding::Uniform { .. });
        let previous = core::mem::replace(&mut self.0, TrackEncoding::Silent);
        if let TrackEncoding::Uniform { bits, data } = previous {
            let count = seven_cck_bit_count(clock_hz);
            let retained = count.min(bits);
            let bytes = packed_bytes(retained);
            cells[..bytes].copy_from_slice(&data[..bytes]);
            if retained % 8 != 0 {
                cells[bytes - 1] &= u8::MAX << (8 - retained % 8);
            }
            if retained < count {
                let mut first_clock = retained.next_multiple_of(2);
                if retained % 2 == 0 && get_bit(&cells, retained - 1) {
                    first_clock += 2;
                }
                for clock in (first_clock..count).step_by(2) {
                    set_bit(&mut cells, clock, true);
                }
            }
            // Each normalization consumes a cell buffer and can retire one raw buffer.
            spare.retired.push(data);
        }
        self.0 = TrackEncoding::SevenCck {
            clock_hz,
            data: cells,
            exceptions: None,
        };
        normalized
    }

    pub(super) fn write_sample(&mut self, tick: u32, pulse: bool, spare: &mut TrackSpare) {
        self.set_sample(tick, pulse, |_| take_reserved(&mut spare.exceptions));
    }

    pub(super) fn replay_sample(&mut self, tick: u32, pulse: bool) {
        self.set_sample(tick, pulse, empty_bits);
    }

    fn set_sample(
        &mut self,
        tick: u32,
        pulse: bool,
        new_exceptions: impl FnOnce(u32) -> Box<[u8]>,
    ) {
        if let TrackEncoding::SevenCck {
            clock_hz,
            data,
            exceptions,
        } = &mut self.0
        {
            let grid = SevenCckGrid::new(*clock_hz);
            match grid.position(tick) {
                Ok(bit) => set_bit(data, bit, pulse),
                Err(bit) => {
                    if exceptions.is_none() && pulse {
                        *exceptions = Some(new_exceptions(grid.turn - grid.cells));
                    }
                    if let Some(bytes) = exceptions {
                        set_bit(bytes, bit, pulse);
                    }
                }
            }
        }
    }

    pub(super) fn has_exceptions(&self) -> bool {
        matches!(
            &self.0,
            TrackEncoding::SevenCck {
                exceptions: Some(_),
                ..
            }
        )
    }

    pub(super) fn ensure_exceptions(&mut self) {
        if let TrackEncoding::SevenCck {
            clock_hz,
            exceptions,
            ..
        } = &mut self.0
        {
            exceptions.get_or_insert_with(|| {
                let grid = SevenCckGrid::new(*clock_hz);
                empty_bits(grid.turn - grid.cells)
            });
        }
    }

    pub(super) fn remove_exceptions(&mut self) {
        if let TrackEncoding::SevenCck { exceptions, .. } = &mut self.0 {
            *exceptions = None;
        }
    }
}

fn uniform_bits_at(tick: u32, bits: u32, turn: u32) -> u32 {
    (u64::from(tick) * u64::from(bits) / u64::from(turn)) as u32
}

fn uniform_boundary(bit: u32, bits: u32, turn: u32) -> u32 {
    (u64::from(bit + 1) * u64::from(turn)).div_ceil(u64::from(bits)) as u32
}

#[derive(Debug, Default)]
pub struct TrackSpare {
    cells: Vec<Box<[u8]>>,
    exceptions: Vec<Box<[u8]>>,
    retired: Vec<Box<[u8]>>,
}

impl TrackSpare {
    pub(super) fn prepare(&mut self, clock_hz: u32, surfaces: usize) {
        self.retired.clear();
        if self.retired.capacity() < surfaces {
            self.retired.reserve(surfaces);
        }
        let grid = SevenCckGrid::new(clock_hz);
        self.cells.resize_with(surfaces, || empty_bits(grid.cells));
        self.exceptions
            .resize_with(surfaces, || empty_bits(grid.turn - grid.cells));
    }
}

impl Clone for TrackSpare {
    fn clone(&self) -> Self {
        Self {
            cells: self.cells.clone(),
            exceptions: self.exceptions.clone(),
            retired: Vec::with_capacity(self.retired.capacity()),
        }
    }
}

pub fn empty_bits(bits: u32) -> Box<[u8]> {
    vec![0; packed_bytes(bits)].into_boxed_slice()
}

fn take_reserved(buffers: &mut Vec<Box<[u8]>>) -> Box<[u8]> {
    buffers.pop().unwrap_or_else(|| {
        config::fatal_emulation_error(format_args!("Floppy physical track reserve exhausted"))
    })
}

impl FloppyDrive {
    pub(super) fn read_distance(&self) -> Option<u32> {
        let surface = usize::from(self.cylinder) * usize::from(crate::HEADS_PER_DISK)
            + usize::from(self.side);
        let track = self.track_data.as_ref()?.get(surface)?;
        track.read_distance(self.motion.angular_tick(), self.motion.clock_hz)
    }

    #[inline]
    pub(super) fn step_media(
        &mut self,
        pins: &crate::FloppyPins,
        recording: &mut crate::Recording,
        spare: &mut TrackSpare,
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
            (recording, spare),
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
        (recording, spare): (&mut crate::Recording, &mut TrackSpare),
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
        let tick = self.motion.angular_tick();
        let hz = self.motion.clock_hz;
        if writing {
            let normalized = track.normalize(hz, spare);
            if let Some(observer) = observer {
                observer.sample(index_in_controller, surface, tick, track, normalized);
            }
            track.write_sample(tick, pulse, spare);
            *active = true;
            (false, index)
        } else {
            (track.pulse_at(tick, hz), index)
        }
    }
}

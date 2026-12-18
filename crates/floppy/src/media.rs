//! Packed magnetic surfaces and exact transition positions.

use crate::FloppyDrive;
use config::floppy_geometry::{
    nominal_turn_cck, uniform_bits_at, uniform_boundary, UniformTrackGrid,
};
use config::VideoStandard;
use serde::{Deserialize, Serialize};

const WRITE_READ_RECOVERY_US: u32 = 1_200;
const BIT_BYTE_MSB: u8 = 0x80;

pub const fn packed_bytes(bits: u32) -> usize {
    bits.div_ceil(u8::BITS) as usize
}

pub fn get_bit(bytes: &[u8], bit: u32) -> bool {
    bytes[(bit / u8::BITS) as usize] & (BIT_BYTE_MSB >> (bit % u8::BITS)) != 0
}

pub fn set_bit(bytes: &mut [u8], bit: u32, value: bool) -> bool {
    let byte = &mut bytes[(bit / u8::BITS) as usize];
    let mask = BIT_BYTE_MSB >> (bit % u8::BITS);
    let previous = *byte;
    *byte = (previous & !mask) | if value { mask } else { 0 };
    *byte != previous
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
    Grid { clock_hz: u32 },
}

#[derive(Debug, Clone)]
pub struct Track(TrackEncoding, Option<(u32, Box<[u8]>)>);

impl Serialize for Track {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl PartialEq for Track {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for Track {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum TrackEncoding {
    Silent,
    Uniform { bits: u32, data: Box<[u8]> },
    Grid(GridTrack),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct GridTrack {
    clock_hz: u32,
    data: Box<[u8]>,
    exceptions: Option<Box<[u8]>>,
}

impl GridTrack {
    fn new(clock_hz: u32, data: Box<[u8]>) -> Self {
        Self {
            clock_hz,
            data,
            exceptions: None,
        }
    }

    fn grid(&self) -> UniformTrackGrid {
        UniformTrackGrid::new(self.clock_hz)
    }

    fn off_grid_pulses(&self, grid: UniformTrackGrid) -> impl Iterator<Item = u32> + '_ {
        self.exceptions
            .iter()
            .flat_map(move |bytes| set_bits(bytes, grid.off_grid_count()))
            .map(move |bit| grid.exceptional_tick(bit))
    }

    fn pulses(&self, grid: UniformTrackGrid) -> impl Iterator<Item = u32> + '_ {
        set_bits(&self.data, grid.bit_count())
            .map(move |bit| grid.boundary(bit))
            .chain(self.off_grid_pulses(grid))
    }

    fn set_sample(
        &mut self,
        grid: UniformTrackGrid,
        tick: u32,
        pulse: bool,
        new_exceptions: impl FnOnce(u32) -> Box<[u8]>,
    ) -> bool {
        match grid.position(tick) {
            Ok(bit) => set_bit(&mut self.data, bit, pulse),
            Err(bit) => {
                if self.exceptions.is_none() && pulse {
                    self.exceptions = Some(new_exceptions(grid.off_grid_count()));
                }
                self.exceptions
                    .as_mut()
                    .is_some_and(|bytes| set_bit(bytes, bit, pulse))
            }
        }
    }

    fn for_clock(&self, clock_hz: u32) -> Self {
        let receiving = UniformTrackGrid::new(clock_hz);
        let mut track = Self::new(clock_hz, empty_bits(receiving.bit_count()));
        for tick in self
            .pulses(self.grid())
            .filter(|&tick| tick < receiving.turn_cck())
        {
            track.set_sample(receiving, tick, true, empty_bits);
        }
        track
    }

    fn read_distance(&self, tick: u32) -> Option<u32> {
        let grid = self.grid();
        let turn = grid.turn_cck();
        let at = tick + 1;
        let before = grid.cells_before(at);
        // The packed stream starts after INDEX. Its last cell crosses at the next INDEX.
        let regular = next_bit(&self.data, before - 1, grid.bit_count())
            .map(|bit| uniform_boundary(bit, grid.bit_count(), turn));
        let exceptional = self.exceptions.as_deref().and_then(|bytes| {
            let limit = regular.unwrap_or(turn);
            let end = limit - grid.cells_before(limit);
            next_bit(bytes, at - before, end).map(|bit| grid.exceptional_tick(bit))
        });
        exceptional.or(regular).map(|next| next - tick)
    }
}

impl<'de> Deserialize<'de> for Track {
    fn deserialize<D: serde::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let encoded = TrackEncoding::deserialize(decoder)?;
        let valid = match &encoded {
            TrackEncoding::Silent => true,
            TrackEncoding::Uniform { bits, data } => {
                *bits != 0 && data.len() == packed_bytes(*bits)
            }
            TrackEncoding::Grid(track) => {
                let grid = track.grid();
                supported_clock(track.clock_hz)
                    && track.data.len() == packed_bytes(grid.bit_count())
                    && track
                        .exceptions
                        .as_ref()
                        .is_none_or(|bytes| bytes.len() == packed_bytes(grid.off_grid_count()))
            }
        };
        if !valid {
            return Err(serde::de::Error::custom("Invalid packed track dimensions"));
        }
        Ok(Self(encoded, None))
    }
}

fn supported_clock(clock_hz: u32) -> bool {
    [VideoStandard::Pal, VideoStandard::Ntsc]
        .into_iter()
        .any(|video| video.color_clock_hz() == clock_hz)
}

impl Track {
    pub const fn silent() -> Self {
        Self(TrackEncoding::Silent, None)
    }

    /// Prepare packed cells on the local grid shared by synthesized reads and recording.
    pub fn from_grid_cells(clock_hz: u32, data: Vec<u8>) -> Result<Self, String> {
        let cells = UniformTrackGrid::new(clock_hz).bit_count();
        if !supported_clock(clock_hz) || data.len() != packed_bytes(cells) {
            return Err("Packed track length does not match the video standard".into());
        }
        Ok(Self(
            TrackEncoding::Grid(GridTrack::new(clock_hz, data.into_boxed_slice())),
            None,
        ))
    }

    /// Prepare one packed turn with uniform angular spacing, including at INDEX.
    pub fn from_packed_revolution(bits: u32, data: Vec<u8>) -> Result<Self, String> {
        if bits == 0 || data.len() != packed_bytes(bits) {
            return Err("Packed revolution length does not match the declared cell count".into());
        }
        Ok(Self(
            TrackEncoding::Uniform {
                bits,
                data: data.into_boxed_slice(),
            },
            None,
        ))
    }

    pub fn timing(&self) -> TrackTiming {
        match &self.0 {
            TrackEncoding::Silent => TrackTiming::Silent,
            TrackEncoding::Uniform { .. } => TrackTiming::Uniform,
            TrackEncoding::Grid(track) => TrackTiming::Grid {
                clock_hz: track.clock_hz,
            },
        }
    }

    /// Retain the mounted pulses that fit within the receiving drive's turn.
    pub(super) fn prepare_for_clock(&mut self, clock_hz: u32) {
        if let TrackEncoding::Grid(track) = &mut self.0 {
            if track.clock_hz != clock_hz {
                *track = track.for_clock(clock_hz);
            }
        }
    }

    pub(super) fn prepare_for_write(&mut self, clock_hz: u32) {
        let TrackEncoding::Uniform { bits, data } = &self.0 else {
            return;
        };
        let count = UniformTrackGrid::new(clock_hz).bit_count();
        if *bits == count {
            self.1 = None;
            return;
        }
        if self.1.as_ref().is_some_and(|(clock, _)| *clock == clock_hz) {
            return;
        }
        let mut cells = empty_bits(count);
        let retained = count.min(*bits);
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
        self.1 = Some((clock_hz, cells));
    }

    /// The meaningful bit count and packed magnetic cells, most significant bit first.
    pub fn packed_cells(&self) -> Option<(u32, &[u8])> {
        match &self.0 {
            TrackEncoding::Silent => None,
            TrackEncoding::Uniform { bits, data } => Some((*bits, data)),
            TrackEncoding::Grid(track) => Some((track.grid().bit_count(), &track.data)),
        }
    }

    /// Ordered, exact angular positions for pulses outside the packed cell boundaries.
    pub fn exceptional_positions(&self) -> Vec<u32> {
        match &self.0 {
            TrackEncoding::Grid(track) => track.off_grid_pulses(track.grid()).collect(),
            _ => Vec::new(),
        }
    }

    /// Fill a message with the complete packed turn and ordered off-grid positions.
    pub fn copy_recording_cells(
        &self,
        packed: &mut Vec<u8>,
        exceptional: &mut Vec<u32>,
    ) -> Option<u32> {
        let TrackEncoding::Grid(track) = &self.0 else {
            return None;
        };
        let grid = track.grid();
        packed.clear();
        packed.reserve_exact(track.data.len());
        packed.extend_from_slice(&track.data);
        exceptional.clear();
        if let Some(bytes) = &track.exceptions {
            // Reserve the payload once. Ignore unused bits in the last byte.
            let (whole, tail) = (grid.off_grid_count() / 8, grid.off_grid_count() % 8);
            let mut count: u32 = bytes[..whole as usize]
                .iter()
                .map(|byte| byte.count_ones())
                .sum();
            if tail != 0 {
                count += (bytes[whole as usize] & (u8::MAX << (8 - tail))).count_ones();
            }
            exceptional.reserve_exact(count as usize);
            exceptional.extend(track.off_grid_pulses(grid));
        }
        Some(grid.bit_count())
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
            TrackEncoding::Grid(track) => match track.grid().position(tick) {
                Ok(bit) => get_bit(&track.data, bit),
                Err(bit) => track
                    .exceptions
                    .as_ref()
                    .is_some_and(|bytes| get_bit(bytes, bit)),
            },
        }
    }

    /// Ordered angular CCK samples over one nominal-speed turn, starting at INDEX.
    pub fn impulse_positions(&self, clock_hz: u32) -> Vec<u32> {
        let mut positions: Vec<u32> = match &self.0 {
            TrackEncoding::Silent => return Vec::new(),
            TrackEncoding::Uniform { bits, data } => {
                let turn = nominal_turn_cck(clock_hz);
                set_bits(data, *bits)
                    .map(|bit| uniform_boundary(bit, *bits, turn) % turn)
                    .collect()
            }
            TrackEncoding::Grid(track) => track.pulses(track.grid()).collect(),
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
            TrackEncoding::Grid(track) => track.read_distance(tick),
        }
    }

    /// Activate the prepared form on the first accepted sample.
    pub(super) fn write_sample(
        &mut self,
        clock_hz: u32,
        tick: u32,
        pulse: bool,
        spare: &mut TrackSpare,
    ) -> bool {
        let changed = match &self.0 {
            TrackEncoding::Grid(_) => false,
            TrackEncoding::Silent if !pulse => return false,
            TrackEncoding::Silent => {
                self.0 =
                    TrackEncoding::Grid(GridTrack::new(clock_hz, take_reserved(&mut spare.cells)));
                false
            }
            TrackEncoding::Uniform { .. } => {
                if let TrackEncoding::Uniform { bits, mut data } =
                    core::mem::replace(&mut self.0, TrackEncoding::Silent)
                {
                    let cells = if bits == UniformTrackGrid::new(clock_hz).bit_count() {
                        if bits % 8 != 0 {
                            let last = data.len() - 1;
                            data[last] &= u8::MAX << (8 - bits % 8);
                        }
                        data
                    } else {
                        spare.retired.push(data);
                        self.1
                            .take()
                            .unwrap_or_else(|| {
                                config::fatal_emulation_error(format_args!(
                                    "Raw floppy track was not prepared before writing"
                                ))
                            })
                            .1
                    };
                    self.0 = TrackEncoding::Grid(GridTrack::new(clock_hz, cells));
                }
                true
            }
        };
        if let TrackEncoding::Grid(track) = &mut self.0 {
            return track.set_sample(track.grid(), tick, pulse, |_| {
                take_reserved(&mut spare.exceptions)
            }) || changed;
        }
        changed
    }
}

#[derive(Debug, Default)]
pub struct TrackSpare {
    cells: Vec<Box<[u8]>>,
    exceptions: Vec<Box<[u8]>>,
    retired: Vec<Box<[u8]>>,
    silent: usize,
    surfaces: usize,
}

impl TrackSpare {
    pub(super) fn prepare(&mut self, clock_hz: u32, silent: usize, surfaces: usize) {
        self.silent = silent;
        self.surfaces = surfaces;
        self.retired.clear();
        self.retired
            .reserve(usize::from(crate::CYLINDERS_PER_DISK) * usize::from(crate::HEADS_PER_DISK));
        self.refill(clock_hz);
    }

    pub(super) fn refill(&mut self, clock_hz: u32) {
        self.retired.clear();
        let grid = UniformTrackGrid::new(clock_hz);
        self.cells
            .resize_with(self.silent, || empty_bits(grid.bit_count()));
        self.exceptions
            .resize_with(self.surfaces, || empty_bits(grid.off_grid_count()));
    }
}

impl Clone for TrackSpare {
    fn clone(&self) -> Self {
        Self {
            cells: self.cells.clone(),
            exceptions: self.exceptions.clone(),
            retired: Vec::with_capacity(self.retired.capacity()),
            silent: self.silent,
            surfaces: self.surfaces,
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
        let surface = self.surface();
        let track = self.track_data.as_ref()?.get(surface)?;
        track.read_distance(self.motion.angular_tick(), self.motion.clock_hz)
    }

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
        let surface = self.surface();
        if let Some(observer) = observer.as_deref_mut() {
            observer.set_open_track(index_in_controller, writing.then_some(surface));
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
            let changed = track.write_sample(hz, tick, pulse, spare);
            if let Some(observer) = observer {
                observer.sample(index_in_controller, surface, tick, hz, changed);
            }
            *active = true;
            (false, index)
        } else {
            (track.pulse_at(tick, hz), index)
        }
    }
}

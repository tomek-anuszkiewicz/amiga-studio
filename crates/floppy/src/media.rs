//! Packed magnetic surfaces and exact transition positions.

mod grid;

use crate::FloppyDrive;
use config::floppy_geometry::{nominal_turn_cck, UniformTrackGrid};
use config::VideoStandard;
use grid::Grid;
use serde::{Deserialize, Serialize};

const WRITE_READ_RECOVERY_US: u32 = 1_200;
const BIT_BYTE_MSB: u8 = 0x80;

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
    Sector { clock_hz: u32 },
    SevenCck { clock_hz: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Track(TrackEncoding);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum TrackEncoding {
    Silent,
    Uniform { bits: u32, data: Box<[u8]> },
    SevenCck(GridTrack),
    Sector(GridTrack),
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

    fn writer_grid(&self) -> Grid {
        Grid::Writer(UniformTrackGrid::new(self.clock_hz))
    }

    fn sector_grid(&self) -> Grid {
        Grid::Sector(UniformTrackGrid::new(self.clock_hz))
    }

    fn off_grid_pulses(&self, grid: Grid) -> impl Iterator<Item = u32> + '_ {
        self.exceptions
            .iter()
            .flat_map(move |bytes| set_bits(bytes, grid.off_grid_count()))
            .map(move |bit| grid.exceptional_tick(bit))
    }

    fn pulses(&self, grid: Grid) -> impl Iterator<Item = u32> + '_ {
        set_bits(&self.data, grid.count())
            .map(move |bit| grid.boundary(bit))
            .chain(self.off_grid_pulses(grid))
    }

    fn set_sample(
        &mut self,
        grid: Grid,
        tick: u32,
        pulse: bool,
        new_exceptions: impl FnOnce(u32) -> Box<[u8]>,
    ) {
        match grid.position(tick) {
            Ok(bit) => set_bit(&mut self.data, bit, pulse),
            Err(bit) => {
                if self.exceptions.is_none() && pulse {
                    self.exceptions = Some(new_exceptions(grid.off_grid_count()));
                }
                if let Some(bytes) = &mut self.exceptions {
                    set_bit(bytes, bit, pulse);
                }
            }
        }
    }

    fn on_writer_grid(&self, source: Grid, clock_hz: u32) -> Self {
        let receiving = Grid::Writer(UniformTrackGrid::new(clock_hz));
        let mut track = Self::new(clock_hz, empty_bits(receiving.count()));
        for tick in self.pulses(source).filter(|&tick| tick < receiving.turn()) {
            track.set_sample(receiving, tick, true, empty_bits);
        }
        track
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
            TrackEncoding::SevenCck(track) | TrackEncoding::Sector(track) => {
                let grid = track.writer_grid();
                supported_clock(track.clock_hz)
                    && track.data.len() == packed_bytes(grid.count())
                    && track
                        .exceptions
                        .as_ref()
                        .is_none_or(|bytes| bytes.len() == packed_bytes(grid.off_grid_count()))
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

impl Track {
    pub const fn silent() -> Self {
        Self(TrackEncoding::Silent)
    }

    pub fn from_seven_cck_cells(clock_hz: u32, data: Vec<u8>) -> Result<Self, String> {
        Self::checked_grid_track(clock_hz, data).map(|track| Self(TrackEncoding::SevenCck(track)))
    }

    /// Prepare synthesized sector cells with uniform angular spacing.
    pub fn from_sector_cells(clock_hz: u32, data: Vec<u8>) -> Result<Self, String> {
        Self::checked_grid_track(clock_hz, data).map(|track| Self(TrackEncoding::Sector(track)))
    }

    fn checked_grid_track(clock_hz: u32, data: Vec<u8>) -> Result<GridTrack, String> {
        let cells = UniformTrackGrid::new(clock_hz).bit_count();
        if !supported_clock(clock_hz) || data.len() != packed_bytes(cells) {
            return Err("Packed track length does not match the video standard".into());
        }
        Ok(GridTrack::new(clock_hz, data.into_boxed_slice()))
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
        match &self.0 {
            TrackEncoding::Silent => TrackTiming::Silent,
            TrackEncoding::Uniform { .. } => TrackTiming::Uniform,
            TrackEncoding::Sector(track) => TrackTiming::Sector {
                clock_hz: track.clock_hz,
            },
            TrackEncoding::SevenCck(track) => TrackTiming::SevenCck {
                clock_hz: track.clock_hz,
            },
        }
    }

    fn grid_track(&self) -> Option<(&GridTrack, Grid)> {
        match &self.0 {
            TrackEncoding::Sector(track) => Some((track, track.sector_grid())),
            TrackEncoding::SevenCck(track) => Some((track, track.writer_grid())),
            _ => None,
        }
    }

    /// Retain the mounted pulses that fit within the receiving drive's turn.
    pub(super) fn prepare_for_clock(&mut self, clock_hz: u32) {
        if let Some((track, grid)) = self.grid_track() {
            if track.clock_hz != clock_hz {
                self.0 = TrackEncoding::SevenCck(track.on_writer_grid(grid, clock_hz));
            }
        }
    }

    /// The meaningful bit count and packed magnetic cells, most significant bit first.
    pub fn packed_cells(&self) -> Option<(u32, &[u8])> {
        match &self.0 {
            TrackEncoding::Silent => None,
            TrackEncoding::Uniform { bits, data } => Some((*bits, data)),
            TrackEncoding::Sector(track) | TrackEncoding::SevenCck(track) => {
                Some((track.writer_grid().count(), &track.data))
            }
        }
    }

    /// Ordered, exact angular positions for pulses outside the packed cell boundaries.
    pub fn exceptional_positions(&self) -> Vec<u32> {
        self.grid_track().map_or_else(Vec::new, |(track, grid)| {
            track.off_grid_pulses(grid).collect()
        })
    }

    /// Complete recording as writer-grid cells and ordered positions outside their boundaries.
    /// Call after detaching a recording from the emulated clock loop.
    pub fn recording_cells(&self) -> Option<(Vec<u8>, Vec<u32>)> {
        let (track, grid) = self.grid_track()?;
        if matches!(grid, Grid::Sector(_)) {
            let recording = track.on_writer_grid(grid, track.clock_hz);
            let exceptions = recording.off_grid_pulses(recording.writer_grid()).collect();
            Some((recording.data.into_vec(), exceptions))
        } else {
            Some((track.data.to_vec(), track.off_grid_pulses(grid).collect()))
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
            TrackEncoding::Sector(_) | TrackEncoding::SevenCck(_) => {
                self.grid_track()
                    .is_some_and(|(track, grid)| match grid.position(tick) {
                        Ok(bit) => get_bit(&track.data, bit),
                        Err(bit) => track
                            .exceptions
                            .as_ref()
                            .is_some_and(|bytes| get_bit(bytes, bit)),
                    })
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
            TrackEncoding::Sector(_) | TrackEncoding::SevenCck(_) => self
                .grid_track()
                .map_or_else(Vec::new, |(track, grid)| track.pulses(grid).collect()),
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
            TrackEncoding::Sector(_) | TrackEncoding::SevenCck(_) => {
                let (track, grid) = self.grid_track()?;
                grid.read_distance(tick, &track.data, track.exceptions.as_deref())
            }
        }
    }

    /// Normalize before the first accepted write, moving the old allocation off-clock.
    pub(super) fn normalize(&mut self, clock_hz: u32, spare: &mut TrackSpare) -> bool {
        if matches!(
            self.0,
            TrackEncoding::Sector(_) | TrackEncoding::SevenCck(_)
        ) {
            return false;
        }
        let mut cells = take_reserved(&mut spare.cells);
        let normalized = matches!(self.0, TrackEncoding::Uniform { .. });
        let previous = core::mem::replace(&mut self.0, TrackEncoding::Silent);
        if let TrackEncoding::Uniform { bits, data } = previous {
            let count = UniformTrackGrid::new(clock_hz).bit_count();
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
        self.0 = TrackEncoding::SevenCck(GridTrack::new(clock_hz, cells));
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
        if let Some((track, grid)) = self.grid_track_mut() {
            track.set_sample(grid, tick, pulse, new_exceptions);
        }
    }

    fn grid_track_mut(&mut self) -> Option<(&mut GridTrack, Grid)> {
        match &mut self.0 {
            TrackEncoding::Sector(track) => {
                let grid = track.sector_grid();
                Some((track, grid))
            }
            TrackEncoding::SevenCck(track) => {
                let grid = track.writer_grid();
                Some((track, grid))
            }
            _ => None,
        }
    }

    pub(super) fn has_exceptions(&self) -> bool {
        self.grid_track()
            .is_some_and(|(track, _)| track.exceptions.is_some())
    }

    pub(super) fn ensure_exceptions(&mut self) {
        if let Some((track, grid)) = self.grid_track_mut() {
            track
                .exceptions
                .get_or_insert_with(|| empty_bits(grid.off_grid_count()));
        }
    }

    pub(super) fn remove_exceptions(&mut self) {
        if let Some((track, _)) = self.grid_track_mut() {
            track.exceptions = None;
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
        let grid = UniformTrackGrid::new(clock_hz);
        self.cells
            .resize_with(surfaces, || empty_bits(grid.bit_count()));
        self.exceptions
            .resize_with(surfaces, || empty_bits(grid.off_grid_count()));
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

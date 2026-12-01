//! Amiga 500 floppy drive controls, sense lines and host-owned image buffers.
//!
//! Models the 3.5-inch Double Density drive mechanics (80 cylinders, 2 heads,
//! Chinon F-354E), track geometry, and multi-chip hardware coordination
//! across CIA-A sensing ($BFE001), CIA-B mechanics ($BFD100), and Paula MFM DMA ($DFF020..$DFF024).

pub mod mfm;
pub use mfm::*;
mod media;
mod motion;
mod schedule;
pub use media::Track;
pub use schedule::ScheduledFloppy;
mod recording;
use recording::Recording;
pub use recording::{FloppyRecording, FloppyRecordingProgress, RawTrackRecording, RecordedSector};
mod image;
pub use image::{validate_adf, MAX_ADF_BYTES};

use config::FLOPPY_DRIVE_COUNT;
use serde::{Deserialize, Serialize};

mod pins;
pub use pins::{DiskSignalSource, FloppyInputs, FloppyPins};

const CONTROL_RELEASED: u8 = u8::MAX;

const BIT_CONTROL_MOTOR: u8 = 0x80;
const BIT_CONTROL_SIDE: u8 = 0x04;
const BIT_CONTROL_STEP: u8 = 0x01;
const BIT_CONTROL_DIRECTION: u8 = 0x02;
const BIT_CONTROL_SELECT_FIRST: u8 = 1 << 3;
const LOWER_SIDE: u8 = 0;
const UPPER_SIDE: u8 = 1;
const BIT_STATUS_READY_SHIFT: u8 = 5;
const BIT_STATUS_TRACK_ZERO_SHIFT: u8 = 4;
const BIT_STATUS_WRITE_PROTECT_SHIFT: u8 = 3;
const BIT_STATUS_CHANGED_SHIFT: u8 = 2;
const STATUS_RELEASED: u8 = 0x3C;
const HEAD_TRAVEL_US: u32 = 3_000;
const HEAD_SETTLE_US: u32 = 15_000;
const SIDE_READ_RECOVERY_US: u32 = 100;

/// Standard Double Density disk geometry constants
const CYLINDERS_PER_DISK: u8 = 80;
const HEADS_PER_DISK: u8 = 2;
pub const TRACKS_PER_DISK: usize = (CYLINDERS_PER_DISK as usize) * (HEADS_PER_DISK as usize);
pub const SECTORS_PER_TRACK: usize = 11;
pub const SECTOR_DATA_BYTES: usize = 512;
pub const FORMATTED_DISK_BYTES: usize = TRACKS_PER_DISK * SECTORS_PER_TRACK * SECTOR_DATA_BYTES; // 901,120 bytes (880 KB)

/// Writable tracks of a disk, independent of the drive that holds it.
#[derive(Debug)]
pub struct FloppyDisk {
    tracks: Vec<media::Track>,
    write_protected: bool,
}

impl FloppyDisk {
    pub fn into_tracks(self) -> Vec<Track> {
        self.tracks
    }
}

/// Individual 3.5-inch floppy disk drive (DF0: to DF3:)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloppyDrive<Tracks = Option<Vec<Track>>> {
    /// Physical attachment, independent of whether media is inserted.
    pub connected: bool,
    /// Active cylinder head position (0..79)
    pub cylinder: u8,
    /// Active head/surface (0 = Lower, 1 = Upper)
    pub side: u8,
    /// MOTOR command latched at selection.
    pub motor_on: bool,
    /// True if drive unit is currently selected by CIA-B
    pub selected: bool,
    /// True if a disk image is currently inserted
    pub disk_inserted: bool,
    /// True if write protection tab is engaged
    pub write_protected: bool,
    /// Disk change hardware flip-flop: set when disk is removed/changed;
    /// cleared only when a disk is present AND a step pulse is received!
    pub disk_change_flip_flop: bool,
    /// Media storage for the live drives or a snapshot format.
    track_data: Tracks,
    #[serde(flatten)]
    motion: DriveMotion,
}

/// Drive timing in the configured video standard's CCK domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct DriveMotion {
    clock_hz: u32,
    spindle_speed: u32,
    spindle_fraction: u32,
    rotation_bit: u32,
    cell_phase: u32,
    index_window: bool,
    /// Destination cylinder and remaining travel in CCK.
    head_travel: Option<(u8, u32)>,
    settle_cck: u32,
    read_recovery_cck: u32,
    writing: bool,
}

impl DriveMotion {
    fn new(standard: config::VideoStandard) -> Self {
        Self {
            clock_hz: standard.color_clock_hz(),
            spindle_speed: 0,
            spindle_fraction: 0,
            rotation_bit: 0,
            cell_phase: 0,
            index_window: false,
            head_travel: None,
            settle_cck: 0,
            read_recovery_cck: 0,
            writing: false,
        }
    }
}

impl<Tracks> FloppyDrive<Tracks> {
    pub fn tracks(&self) -> &Tracks {
        &self.track_data
    }

    /// Returns true if the drive head is at Track 0 (cylinder 0)
    #[inline]
    pub fn is_track0(&self) -> bool {
        self.cylinder == 0
    }

    /// Returns true if the drive is ready (spindle motor spinning and disk inserted)
    #[inline]
    pub fn is_ready(&self) -> bool {
        self.motor_on
            && self.disk_inserted
            && self.motion.spindle_speed == self.nominal_spindle_speed()
    }

    /// Returns true if the write protection tab is engaged
    #[inline]
    fn is_write_protected(&self) -> bool {
        self.write_protected
    }

    /// Returns true if the disk change condition is active (disk removed or unverified)
    #[inline]
    pub fn is_disk_changed(&self) -> bool {
        !self.disk_inserted || self.disk_change_flip_flop
    }

    /// Converts the stored media without latching an insertion or changing the spindle.
    pub fn with_tracks<Output>(&self, tracks: Output) -> FloppyDrive<Output> {
        FloppyDrive {
            connected: self.connected,
            cylinder: self.cylinder,
            side: self.side,
            motor_on: self.motor_on,
            selected: self.selected,
            disk_inserted: self.disk_inserted,
            write_protected: self.write_protected,
            disk_change_flip_flop: self.disk_change_flip_flop,
            track_data: tracks,
            motion: self.motion,
        }
    }
}

impl<Tracks: std::borrow::Borrow<Option<Vec<Track>>>> FloppyDrive<Tracks> {
    /// Compares every stored track with the encoded ADF, including raw writes.
    /// Returns `None` when the supplied bytes do not form a supported ADF.
    pub fn tracks_match_adf(&self, data: &[u8]) -> Option<bool> {
        let expected = FloppyDisk::from_adf(data).ok()?;
        Some(self.track_data.borrow().as_ref() == Some(&expected.tracks))
    }
}

impl Default for FloppyDrive {
    fn default() -> Self {
        Self {
            connected: true,
            cylinder: 0,
            side: LOWER_SIDE,
            motor_on: false,
            selected: false,
            disk_inserted: false,
            write_protected: false,
            disk_change_flip_flop: true, // Power-on with no disk inserted
            track_data: None,
            motion: DriveMotion::new(config::VideoStandard::Pal),
        }
    }
}

impl FloppyDrive {
    /// Electronic reset stops the motor, retaining physical media and head position.
    pub fn reset(&mut self) {
        self.side = LOWER_SIDE;
        self.motor_on = false;
        self.selected = false;
        self.motion.spindle_speed = 0;
        self.motion.head_travel = None;
        self.motion.settle_cck = 0;
        self.motion.read_recovery_cck = 0;
        self.motion.writing = false;
    }

    /// Action method: sets head side (0 = lower head, 1 = upper head)
    #[inline]
    fn set_side(&mut self, side: u8) {
        if self.side != side {
            self.side = side;
            self.motion.read_recovery_cck = self
                .motion
                .read_recovery_cck
                .max(self.delay_us(SIDE_READ_RECOVERY_US));
        }
    }

    /// Action method: steps the head one cylinder inward or outward.
    /// If a disk is inserted, receiving a step pulse clears the `_CHNG` flip-flop.
    fn step_pulse(&mut self, inward: bool) {
        if self.disk_inserted {
            self.disk_change_flip_flop = false;
        }
        let next = if inward {
            (self.cylinder + 1).min(CYLINDERS_PER_DISK - 1)
        } else {
            self.cylinder.saturating_sub(1)
        };
        if next != self.cylinder && self.motion.head_travel.is_none() {
            self.motion.head_travel = Some((next, self.delay_us(HEAD_TRAVEL_US)));
            self.motion.settle_cck = self.delay_us(HEAD_SETTLE_US);
        }
    }

    fn delay_us(&self, micros: u32) -> u32 {
        (u64::from(self.motion.clock_hz) * u64::from(micros)).div_ceil(1_000_000) as u32
    }

    fn has_spindle_work(&self) -> bool {
        self.motion.spindle_speed != 0
            || (self.disk_inserted && self.motor_on)
            || self.motion.writing
    }

    /// Inserts a floppy disk image into the drive
    pub fn insert_disk(&mut self, data: &[u8]) -> bool {
        let Ok(mut disk) = FloppyDisk::from_adf(data) else {
            return false;
        };
        disk.write_protected = self.write_protected;
        self.replace_disk(Some(disk));
        true
    }

    /// Ejects the disk from the drive
    pub fn eject_disk(&mut self) {
        self.replace_disk(None);
    }

    /// Moves the disk and its write protection tab, retaining drive mechanics.
    pub fn replace_disk(&mut self, disk: Option<FloppyDisk>) -> Option<FloppyDisk> {
        let ejected = self.track_data.take().map(|tracks| FloppyDisk {
            tracks,
            write_protected: self.write_protected,
        });
        self.disk_inserted = disk.is_some();
        self.signal_disk_change();
        self.motion.writing = false;
        if let Some(disk) = disk {
            self.write_protected = disk.write_protected;
            self.track_data = Some(disk.tracks);
        }
        ejected
    }

    /// Asserts the change signal until a step pulse acknowledges the mounted disk.
    pub fn signal_disk_change(&mut self) {
        self.disk_change_flip_flop = true;
    }

    fn apply_control(&mut self, control: DriveControl) {
        self.selected = control.selected;
        self.motor_on = control.motor_on;
        if control.selected {
            self.set_side(control.side);
            if let Some(inward) = control.step {
                self.step_pulse(inward);
            }
        }
    }

    fn index_high(&self) -> bool {
        !(self.selected
            && self.disk_inserted
            && self.motion.spindle_speed != 0
            && self.motion.index_window)
    }

    fn current_outputs(&self, pins: &FloppyPins, index: usize) -> DriveOutputs {
        if !self.connected {
            return DriveOutputs::RELEASED;
        }
        let rotating = self.selected && self.disk_inserted && self.motion.spindle_speed != 0;
        let can_pulse = rotating
            && pins.write_enable_high
            && self.motion.read_recovery_cck == 0
            && self.motion.head_travel.is_none()
            && self.motion.settle_cck == 0
            && self.motion.spindle_fraction < self.motion.spindle_speed;
        let surface =
            usize::from(self.cylinder) * usize::from(HEADS_PER_DISK) + usize::from(self.side);
        let pulse = can_pulse
            && !pins.read_data_high
            && self
                .track_data
                .as_ref()
                .and_then(|tracks| tracks.get(surface))
                .is_some_and(|track| {
                    track.transition(
                        self.motion.rotation_bit,
                        self.motion.cell_phase,
                        self.motion.clock_hz,
                    )
                });
        DriveOutputs {
            has_media: self.track_data.is_some(),
            index_high: self.index_high(),
            read_high: !pulse,
            sense: self.sense_output(index != 0),
        }
    }

    fn step_outputs(
        &mut self,
        pins: &FloppyPins,
        recording: &mut Recording,
        number: usize,
    ) -> DriveOutputs {
        if !self.connected {
            return DriveOutputs::RELEASED;
        }
        let (transition, index) = self.step_media(pins, recording, number);
        DriveOutputs {
            has_media: self.track_data.is_some(),
            read_high: !transition,
            index_high: !index,
            sense: self.sense_output(number != 0),
        }
    }

    fn sense_output(&self, external: bool) -> u8 {
        if !self.selected {
            return STATUS_RELEASED;
        }
        // Every bit of the supported external DD drive ID is one,
        // active low on READY while the motor is off (TRM section 1).
        let ready = self.is_ready() || (external && !self.motor_on);
        let asserted = (u8::from(ready) << BIT_STATUS_READY_SHIFT)
            | (u8::from(self.is_track0()) << BIT_STATUS_TRACK_ZERO_SHIFT)
            | (u8::from(self.is_write_protected()) << BIT_STATUS_WRITE_PROTECT_SHIFT)
            | (u8::from(self.is_disk_changed()) << BIT_STATUS_CHANGED_SHIFT);
        STATUS_RELEASED & !asserted
    }
}

#[derive(Debug, Clone, Copy)]
struct DriveOutputs {
    has_media: bool,
    read_high: bool,
    index_high: bool,
    sense: u8,
}

impl DriveOutputs {
    const RELEASED: Self = Self {
        has_media: false,
        read_high: true,
        index_high: true,
        sense: STATUS_RELEASED,
    };

    fn merge(&mut self, other: Self) {
        self.has_media |= other.has_media;
        self.read_high &= other.read_high;
        self.index_high &= other.index_high;
        self.sense &= other.sense;
    }
}

/// Decoded connector controls; motor latching uses the level before selection.
#[derive(Debug, Clone, Copy)]
struct DriveControl {
    pub selected: bool,
    pub motor_on: bool,
    pub side: u8,
    pub step: Option<bool>,
}

#[derive(Debug)]
pub struct DiskControlActivity {
    pub events: [bool; FLOPPY_DRIVE_COUNT],
    pub recipients: [bool; FLOPPY_DRIVE_COUNT],
}

/// Four drives and the captured connector boundary; disk registers live in Paula.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloppyController<Drive = FloppyDrive> {
    #[serde(flatten)]
    connector: DriveConnector,
    pub drives: [Drive; FLOPPY_DRIVE_COUNT],
    media_output_active: bool,
    #[serde(skip)]
    recording: Recording,
}

/// Pin levels and the last control byte accepted at the connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveConnector {
    pub pins: FloppyPins,
    prev_ciab_prb: u8,
}

impl<Drive> std::ops::Deref for FloppyController<Drive> {
    type Target = DriveConnector;

    fn deref(&self) -> &Self::Target {
        &self.connector
    }
}

impl<Drive> std::ops::DerefMut for FloppyController<Drive> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.connector
    }
}

impl<Tracks> FloppyController<FloppyDrive<Tracks>> {
    /// Replace track storage for each drive while retaining its saved mechanics and pins.
    pub fn with_track_storage<Output>(
        &self,
        mut tracks: impl FnMut(usize) -> Output,
    ) -> FloppyController<FloppyDrive<Output>> {
        FloppyController {
            connector: self.connector,
            drives: core::array::from_fn(|index| self.drives[index].with_tracks(tracks(index))),
            media_output_active: self.media_output_active,
            recording: Recording::Disabled,
        }
    }
}

impl Default for FloppyController {
    fn default() -> Self {
        Self::new(config::VideoStandard::Pal)
    }
}

impl FloppyController {
    pub fn new(video: config::VideoStandard) -> Self {
        Self {
            connector: DriveConnector {
                pins: FloppyPins::default(),
                prev_ciab_prb: CONTROL_RELEASED,
            },
            drives: core::array::from_fn(|index| FloppyDrive {
                connected: index == 0,
                motion: DriveMotion::new(video),
                ..FloppyDrive::default()
            }),
            media_output_active: false,
            recording: Recording::Disabled,
        }
    }

    /// Configure physical attachments before launch; DF0 is the internal drive.
    pub fn set_connections(&mut self, connected: [bool; FLOPPY_DRIVE_COUNT]) -> Result<(), String> {
        if !connected[0] {
            return Err("The internal DF0 drive must remain connected".into());
        }
        for (index, attached) in connected.iter().enumerate() {
            if !attached {
                self.finish_floppy_recording(index);
            }
        }
        self.detach_closed_recordings();
        for (index, connected) in connected.into_iter().enumerate() {
            let drive = &mut self.drives[index];
            drive.connected = connected;
            if !connected {
                drive.reset();
                drive.eject_disk();
            }
        }
        Ok(())
    }

    pub fn reset(&mut self) {
        self.finish_floppy_recordings();
        self.pins = FloppyPins::default();
        self.prev_ciab_prb = CONTROL_RELEASED;
        self.media_output_active = false;
        for drive in &mut self.drives {
            drive.reset();
        }
    }

    /// Projects the next connector control delivery from the existing mechanical state.
    /// The motherboard can inspect these transitions without applying them early.
    fn control_states(&self, control: u8) -> [DriveControl; FLOPPY_DRIVE_COUNT] {
        let previous = self.prev_ciab_prb;
        core::array::from_fn(|index| {
            let drive = &self.drives[index];
            let select = BIT_CONTROL_SELECT_FIRST << index;
            let selected = drive.connected && control & select == 0;
            DriveControl {
                selected,
                motor_on: if selected && previous & select != 0 {
                    previous & BIT_CONTROL_MOTOR == 0
                } else {
                    drive.motor_on
                },
                side: if control & BIT_CONTROL_SIDE == 0 {
                    UPPER_SIDE
                } else {
                    LOWER_SIDE
                },
                step: if selected
                    && previous & BIT_CONTROL_STEP == 0
                    && control & BIT_CONTROL_STEP != 0
                {
                    Some(control & BIT_CONTROL_DIRECTION == 0)
                } else {
                    None
                },
            }
        })
    }

    /// Routes control changes to host activity counters without stepping the connector.
    pub fn observe_disk_controls(&self, levels: u8) -> Option<DiskControlActivity> {
        if levels == self.prev_ciab_prb {
            return None;
        }
        let controls = self.control_states(levels);
        Some(DiskControlActivity {
            events: core::array::from_fn(|index| {
                let next = controls[index];
                let drive = &self.drives[index];
                drive.connected
                    && (next.selected != drive.selected
                        || next.motor_on != drive.motor_on
                        || next.step.is_some())
            }),
            recipients: self.transfer_recipients(&controls),
        })
    }

    pub fn disk_activity_recipients(&self, levels: u8) -> [bool; FLOPPY_DRIVE_COUNT] {
        self.transfer_recipients(&self.control_states(levels))
    }

    fn transfer_recipients(
        &self,
        controls: &[DriveControl; FLOPPY_DRIVE_COUNT],
    ) -> [bool; FLOPPY_DRIVE_COUNT] {
        core::array::from_fn(|i| {
            controls[i].selected && controls[i].motor_on && self.drives[i].disk_inserted
        })
    }

    /// All selected open-collector sense outputs resolve together, low dominant.
    pub fn sample_ciaa_port_a_inputs(&self) -> u8 {
        self.drives
            .iter()
            .enumerate()
            .filter(|(_, drive)| drive.connected)
            .fold(STATUS_RELEASED, |levels, (index, drive)| {
                levels & drive.sense_output(index != 0)
            })
    }
}

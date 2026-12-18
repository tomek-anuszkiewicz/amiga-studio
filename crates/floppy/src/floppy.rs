//! Amiga 500 floppy drive controls, sense lines and host-owned image buffers.
//!
//! Models the 3.5-inch Double Density drive mechanics (80 cylinders, 2 heads,
//! Chinon F-354E), track geometry, and multi-chip hardware coordination
//! across CIA-A sensing ($BFE001), CIA-B mechanics ($BFD100), and Paula MFM DMA ($DFF020..$DFF024).

mod media;
mod motion;
mod schedule;
pub use media::{Track, TrackTiming};
pub use schedule::ScheduledFloppy;
mod recording;
use recording::Recording;
#[cfg(feature = "test-observation")]
pub use recording::WriteSpan;
pub use recording::{ChangedTrack, FloppyRecordingProgress, CHANGED_TRACK_CAPACITY};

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
const SPINDLE_STEPS_PER_SECOND: u32 = 500_000;

/// Standard Double Density disk geometry constants
const CYLINDERS_PER_DISK: u8 = 80;
const HEADS_PER_DISK: u8 = 2;
pub const TRACKS_PER_DISK: usize = (CYLINDERS_PER_DISK as usize) * (HEADS_PER_DISK as usize);
/// Writable tracks of a disk, independent of the drive that holds it.
#[derive(Clone, Debug)]
pub struct FloppyDisk {
    tracks: Vec<media::Track>,
    write_protected: bool,
}

impl FloppyDisk {
    /// Assemble the two prepared surfaces of each of the 80 cylinders.
    pub fn from_tracks(tracks: Vec<Track>) -> Result<Self, String> {
        if tracks.len() != TRACKS_PER_DISK {
            return Err(format!(
                "Expected {TRACKS_PER_DISK} floppy surfaces, got {}",
                tracks.len()
            ));
        }
        Ok(Self {
            tracks,
            write_protected: false,
        })
    }

    pub fn into_tracks(self) -> Vec<Track> {
        self.tracks
    }

    /// Prepare a saved source for the video standard of the machine being restored.
    pub fn prepare_for_video(&mut self, video: config::VideoStandard) {
        prepare_track_clocks(&mut self.tracks, video.color_clock_hz());
    }
}

fn prepare_track_clocks(tracks: &mut [Track], clock_hz: u32) {
    for track in tracks {
        track.prepare_for_clock(clock_hz);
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
    #[serde(skip)]
    media_revision: u64,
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
    fn angular_tick(&self) -> u32 {
        ((u64::from(self.rotation_bit) * u64::from(self.clock_hz) + u64::from(self.cell_phase))
            / u64::from(SPINDLE_STEPS_PER_SECOND)) as u32
    }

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
    pub fn is_track0(&self) -> bool {
        self.cylinder == 0
    }

    /// Returns true if the drive is ready (spindle motor spinning and disk inserted)
    pub fn is_ready(&self) -> bool {
        self.motor_on
            && self.disk_inserted
            && self.motion.spindle_speed == self.nominal_spindle_speed()
    }

    /// Returns true if the write protection tab is engaged
    fn is_write_protected(&self) -> bool {
        self.write_protected
    }

    /// Returns true if the disk change condition is active (disk removed or unverified)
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
            media_revision: 0,
            motion: self.motion,
        }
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
            media_revision: 0,
            motion: DriveMotion::new(config::VideoStandard::Pal),
        }
    }
}

impl FloppyDrive {
    fn surface(&self) -> usize {
        usize::from(self.cylinder) * usize::from(HEADS_PER_DISK) + usize::from(self.side)
    }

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
    fn step_pulse(&mut self, inward: bool) -> bool {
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
            return true;
        }
        false
    }

    fn delay_us(&self, micros: u32) -> u32 {
        (u64::from(self.motion.clock_hz) * u64::from(micros)).div_ceil(1_000_000) as u32
    }

    fn needs_track_reserve(&self) -> bool {
        self.connected && self.disk_inserted && !self.write_protected && self.track_data.is_some()
    }

    fn has_spindle_work(&self) -> bool {
        self.motion.spindle_speed != 0
            || (self.disk_inserted && self.motor_on)
            || self.motion.writing
    }

    /// Insert prepared surfaces with the drive's current protection setting.
    pub fn insert_disk(&mut self, mut disk: FloppyDisk) {
        disk.write_protected = self.write_protected;
        self.replace_disk(Some(disk));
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
        self.media_revision = self.media_revision.wrapping_add(1);
        self.disk_inserted = disk.is_some();
        self.signal_disk_change();
        self.motion.writing = false;
        if let Some(disk) = disk {
            self.write_protected = disk.write_protected;
            self.track_data = Some(disk.tracks);
            self.prepare_track_clocks();
        }
        ejected
    }

    fn prepare_track_clocks(&mut self) {
        if let Some(tracks) = &mut self.track_data {
            prepare_track_clocks(tracks, self.motion.clock_hz);
        }
    }

    /// Asserts the change signal until a step pulse acknowledges the mounted disk.
    pub fn signal_disk_change(&mut self) {
        self.disk_change_flip_flop = true;
    }

    fn apply_control(&mut self, control: DriveControl) -> bool {
        self.selected = control.selected;
        self.motor_on = control.motor_on;
        if control.selected {
            self.set_side(control.side);
            if let Some(inward) = control.step {
                return self.step_pulse(inward);
            }
        }
        false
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
                    track.pulse_at(self.motion.angular_tick(), self.motion.clock_hz)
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
        spare: &mut media::TrackSpare,
        number: usize,
        active: &mut bool,
    ) -> DriveOutputs {
        if !self.connected {
            return DriveOutputs::RELEASED;
        }
        let (transition, index) = self.step_media(pins, recording, spare, number, active);
        *active |= transition;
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
        for (index, connected) in connected.into_iter().enumerate() {
            let drive = &mut self.drives[index];
            drive.connected = connected;
            if !connected {
                drive.reset();
                drive.eject_disk();
                self.discard_floppy_changes(index);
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

    /// Decode the delivered levels using the motor data present before selection.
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

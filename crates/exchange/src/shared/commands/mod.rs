//! Owned commands and coherent results crossing the host machine-owner boundary.

use crate::machine_config::{DeviceKind, VideoStandard, FLOPPY_DRIVE_COUNT};
use crate::media::{
    DiskBinding, DiskBindingId, DiskSource, MachineSetup, PreparedDisk, SourceImage, StartupDisk,
};
use crate::rtc_battery::RtcBattery;
use crate::save_metadata::{SaveAssociation, SaveDocumentReply, SaveDocumentRequest};

#[cfg(not(target_arch = "wasm32"))]
mod studio;
#[cfg(not(target_arch = "wasm32"))]
pub use studio::{
    EditRegister, HistoryCommand, StudioCommand, StudioValue, ViewMode, MAX_INSPECTION_BYTES,
};

pub const HOST_QUEUE_CAPACITY: usize = 64;

/// A request from the worker to prepare one disk for the receiving clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadMedia {
    pub request: u64,
    pub generation: u64,
    /// Uses FLOPPY_DRIVE_COUNT for a Library relocation without a mounted drive.
    pub drive: usize,
    pub disk_id: String,
    pub video: VideoStandard,
    pub read_only: bool,
    pub kind: MediaReadKind,
    pub error_context: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaReadKind {
    Open {
        source: DiskSource,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Library {
        game_id: String,
    },
    Restore {
        game_id: Option<String>,
        locator: Option<String>,
        saved_id: Option<String>,
        current_id: Option<String>,
        setup_id: Option<String>,
        candidates: Vec<(String, DiskSource)>,
        expected_base: Option<String>,
        from_ram: bool,
    },
    Refresh {
        binding: DiskBindingId,
    },
    Capture {
        binding: DiskBindingId,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Relocate {
        binding: DiskBindingId,
        source: DiskSource,
    },
    /// Validate a relocated Library source that has no live drive binding.
    #[cfg(not(target_arch = "wasm32"))]
    ValidateRelocation {
        source: DiskSource,
    },
}

/// The host's answer for one source in an outstanding operation.
#[derive(Debug)]
pub struct MediaPrepared {
    pub request: u64,
    pub generation: u64,
    pub drive: usize,
    pub disk_id: String,
    pub video: VideoStandard,
    pub disk: Option<PreparedDisk>,
    pub binding: Option<DiskBinding>,
    pub selected_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountAccepted {
    pub mount_id: u64,
    pub binding: DiskBindingId,
    pub drive: usize,
    pub disk_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MountRetired {
    pub mount_id: u64,
    pub binding: DiskBindingId,
}

#[derive(Debug)]
pub struct DiskWriteFinished {
    pub mount_id: u64,
    pub binding: Option<DiskBindingId>,
    pub drive: usize,
    pub sequence: u64,
    pub writable: Option<bool>,
    pub result: Result<(), StorageFailure>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
pub struct ReadRestoreRom {
    pub request: u64,
    pub generation: u64,
    pub sha256: String,
    pub name: Option<String>,
    pub candidates: Vec<crate::media::RomFile>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct RestoreRomPrepared {
    pub request: u64,
    pub generation: u64,
    pub rom: Result<SourceImage, String>,
}

/// The complete magnetic contents of one eligible track at collection.
#[derive(Debug)]
pub struct CompletedTrack {
    pub(crate) mount_id: u64,
    pub(crate) binding: Option<DiskBindingId>,
    pub(crate) sequence: u64,
    pub(crate) drive: usize,
    pub(crate) disk_id: String,
    pub(crate) name: String,
    pub(crate) surface: usize,
    pub(crate) clock_hz: u32,
    pub(crate) turn_cck: u32,
    pub(crate) bit_count: u32,
    pub(crate) packed_bits: Vec<u8>,
    pub(crate) exceptional_positions: Vec<u32>,
}

impl CompletedTrack {
    pub fn mount_id(&self) -> u64 {
        self.mount_id
    }

    pub fn binding(&self) -> Option<DiskBindingId> {
        self.binding
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    pub fn drive(&self) -> usize {
        self.drive
    }

    pub fn disk_id(&self) -> &str {
        &self.disk_id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn surface(&self) -> usize {
        self.surface
    }

    pub fn clock_hz(&self) -> u32 {
        self.clock_hz
    }

    pub fn turn_cck(&self) -> u32 {
        self.turn_cck
    }

    pub fn bit_count(&self) -> u32 {
        self.bit_count
    }

    pub fn packed_bits(&self) -> &[u8] {
        &self.packed_bits
    }

    pub fn exceptional_positions(&self) -> &[u32] {
        &self.exceptional_positions
    }
}

#[derive(Debug)]
pub struct GameStartup {
    pub read_only: [bool; FLOPPY_DRIVE_COUNT],
    pub game_id: String,
    pub disks: [Option<StartupDisk>; FLOPPY_DRIVE_COUNT],
    pub disk_files: [Option<DiskSource>; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug, Default)]
pub struct RestoreMedia {
    pub roms: Vec<SourceImage>,
    #[cfg(not(target_arch = "wasm32"))]
    pub rom_files: Vec<crate::media::RomFile>,
    #[cfg(target_arch = "wasm32")]
    pub saved_bases: Option<std::collections::BTreeMap<String, String>>,
    pub disks: Vec<(String, PreparedDisk)>,
    pub disk_files: Vec<(String, DiskSource)>,
    pub manual_assignments: [Option<String>; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug)]
pub enum HostCommand {
    /// Return the raster at this exact stopped machine coordinate.
    CurrentPicture {
        cck: u64,
    },
    Run,
    Pause,
    PauseForNavigation,
    #[cfg(feature = "fps-benchmark")]
    Fps(crate::fps::FpsCommand),
    #[cfg(not(target_arch = "wasm32"))]
    SwitchView(ViewMode),
    #[cfg(not(target_arch = "wasm32"))]
    Studio(StudioCommand),
    Slower,
    Faster,
    Reset,
    ResetWarm,
    ResetPlayer(Option<GameStartup>),
    Observe(HostObservation),
    Launch {
        setup: MachineSetup,
        association: SaveAssociation,
        rom_name: Option<String>,
        disk_names: [Option<String>; FLOPPY_DRIVE_COUNT],
        disk_files: [Option<DiskSource>; FLOPPY_DRIVE_COUNT],
        read_only: [bool; FLOPPY_DRIVE_COUNT],
    },
    MountDisk {
        read_only: bool,
        drive: usize,
        prepared: Option<PreparedDisk>,
        disk_id: Option<String>,
        name: Option<String>,
        file: Option<DiskSource>,
    },
    #[cfg(not(target_arch = "wasm32"))]
    MountLibraryDisk {
        drive: usize,
        game_id: String,
        disk_id: String,
        name: Option<String>,
    },
    SetDiskReadOnly {
        drive: usize,
        read_only: bool,
    },
    #[cfg(not(target_arch = "wasm32"))]
    RelocateLibraryDisks {
        game_id: String,
        disk_files: Vec<(String, DiskSource)>,
    },
    ReconfigurePorts([DeviceKind; 2]),
    SaveSnapshot,
    SaveDocument(SaveDocumentRequest),
    RestorePlayer {
        #[cfg(not(target_arch = "wasm32"))]
        show_game: bool,
        json: String,
        media: RestoreMedia,
        game_id: Option<String>,
        ports: [DeviceKind; 2],
        resume: bool,
    },
    LoadPlayerQuick {
        #[cfg(not(target_arch = "wasm32"))]
        show_game: bool,
        json: String,
        media: RestoreMedia,
        game_id: String,
        ports: [DeviceKind; 2],
    },
    QuickSave,
    QuickLoad {
        media: RestoreMedia,
        ports: [DeviceKind; 2],
    },
    SupplyUtc(i64),
    LoadRtcBattery(RtcBattery),
    Shutdown,
    MediaPrepared(MediaPrepared),
    DiskWriteFinished(DiskWriteFinished),
    #[cfg(not(target_arch = "wasm32"))]
    RestoreRomPrepared(RestoreRomPrepared),
}

impl HostCommand {
    pub(crate) fn selection_drive(&self) -> Option<usize> {
        match self {
            Self::MountDisk { drive, .. } => Some(*drive),
            #[cfg(not(target_arch = "wasm32"))]
            Self::MountLibraryDisk { drive, .. } => Some(*drive),
            _ => None,
        }
    }

    #[cfg(any(
        all(not(target_arch = "wasm32"), feature = "native-test-observation"),
        all(target_arch = "wasm32", feature = "browser-test-observation")
    ))]
    pub(crate) fn observes_disk_ingress(&self) -> bool {
        match self {
            Self::MountDisk {
                disk_id,
                prepared,
                file,
                ..
            } => disk_id.is_some() || prepared.is_some() || file.is_some(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::MountLibraryDisk { .. } => true,
            Self::Launch { .. } | Self::ResetPlayer(Some(_)) => true,
            command => command.restores_picture(),
        }
    }

    pub fn refreshes_stopped_picture(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let HostCommand::Studio(command) = self {
            return matches!(
                command,
                StudioCommand::StepInstruction
                    | StudioCommand::StepCck
                    | StudioCommand::StepField
                    | StudioCommand::StepLine
                    | StudioCommand::ToggleStatusFlag(_)
                    | StudioCommand::WriteMemory { .. }
                    | StudioCommand::SetRegister { .. }
                    | StudioCommand::History(
                        HistoryCommand::Backward
                            | HistoryCommand::Forward
                            | HistoryCommand::BackwardField
                            | HistoryCommand::ForwardField
                            | HistoryCommand::Live
                            | HistoryCommand::Index(_)
                            | HistoryCommand::Cck(_)
                    )
            );
        }

        false
    }

    pub fn restores_picture(&self) -> bool {
        matches!(
            self,
            Self::RestorePlayer { .. } | Self::LoadPlayerQuick { .. } | Self::QuickLoad { .. }
        )
    }

    pub fn changes_generation(&self) -> bool {
        matches!(
            self,
            Self::Reset
                | Self::ResetWarm
                | Self::ResetPlayer(_)
                | Self::Launch { .. }
                | Self::ReconfigurePorts(_)
        ) || self.restores_picture()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn changes_view(&self, status: HostStatus) -> bool {
        matches!(self, Self::SwitchView(view) if *view != status.view)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl HostCommand {
    pub(crate) fn studio_only(&self) -> bool {
        matches!(self, Self::Studio(_))
    }
}

#[derive(Debug)]
pub struct HostRequest {
    pub id: u64,
    pub generation: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub view_epoch: u64,
    pub command: HostCommand,
}

/// Targeted owner reads that can also run during playback.
#[derive(Debug)]
pub enum HostObservation {
    #[cfg(all(
        not(target_arch = "wasm32"),
        any(test, feature = "native-test-observation")
    ))]
    MachineState,
    Input {
        key: Option<u8>,
    },
    Execution {
        data_register: usize,
        word_address: Option<u32>,
    },
    Drive {
        drive: usize,
        expected: Option<PreparedDisk>,
    },
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    DiskSettlement {
        drive: usize,
    },
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    StartFloppyFrame,
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    FloppyFrame,
    #[cfg(feature = "fps-benchmark")]
    Fps(crate::fps::FpsObservation),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputObservation {
    pub ciaa_port_a_inputs: u8,
    pub potgor: u16,
    pub direction_pins: [u8; 2],
    pub fire1_pressed: [bool; 2],
    pub key_held: Option<bool>,
    pub caps_lock_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostStatus {
    pub revision: u64,
    pub generation: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub view: ViewMode,
    #[cfg(not(target_arch = "wasm32"))]
    pub view_epoch: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub switch_pending: bool,
    pub cck: u64,
    pub input_deliveries: u64,
    pub last_input_cck: u64,
    pub input_poll_seconds: f64,
    pub field_number: u64,
    pub publication: u64,
    pub running: bool,
    pub manually_paused: bool,
    pub continuous_run: bool,
    pub pause_pending: bool,
    pub speed: f64,
    pub fps: f64,
    #[cfg(feature = "fps-benchmark")]
    pub fps_peak_ready: bool,
    pub battery: RtcBattery,
    pub rtc_time: i64,
    pub shutdown: bool,
    pub halted: bool,
    pub stopped: bool,
    pub drive_reset_sequence: u64,
    pub drives: [DriveStatus; FLOPPY_DRIVE_COUNT],
    pub ports: [DeviceKind; 2],
    pub has_quicksave: bool,
}

impl HostStatus {
    pub fn request(self, id: u64, command: HostCommand) -> HostRequest {
        HostRequest {
            id,
            generation: self.generation,
            #[cfg(not(target_arch = "wasm32"))]
            view_epoch: self.view_epoch,
            command,
        }
    }

    pub fn gameplay_enabled(self) -> bool {
        let enabled = self.continuous_run && !self.pause_pending && !self.shutdown && !self.halted;
        #[cfg(not(target_arch = "wasm32"))]
        let enabled = enabled && !self.switch_pending;
        enabled
    }
}

/// A captured save document and the metadata used to publish it.
#[derive(Debug)]
pub struct SaveSnapshot {
    pub json: String,
    pub association: SaveAssociation,
    pub timestamp: u64,
    #[cfg(target_arch = "wasm32")]
    pub screenshot_png: Vec<u8>,
}

#[derive(Debug)]
pub enum HostValue {
    #[cfg(all(
        not(target_arch = "wasm32"),
        any(test, feature = "native-test-observation")
    ))]
    MachineState(crate::test_support::MachineObservation),
    Done,
    MediaPreparationCanceled,
    Input(InputObservation),
    Execution {
        data_register: u32,
        memory_word: Option<u16>,
    },
    Drive {
        inserted: bool,
        tracks_match: Option<bool>,
    },
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    DiskSettlement {
        mount_id: Option<u64>,
        recordings: u64,
        pending: bool,
    },
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    FloppyFrame(String),
    #[cfg(feature = "fps-benchmark")]
    Fps(crate::fps::FpsValue),
    #[cfg(not(target_arch = "wasm32"))]
    Studio(StudioValue),
    Snapshot(SaveSnapshot),
    SaveDocument(SaveDocumentReply),
    PlayerRestored(SaveAssociation),
    PlayerReset([Option<String>; FLOPPY_DRIVE_COUNT]),
}

#[derive(Debug)]
pub struct HostReply {
    pub id: u64,
    pub status: HostStatus,
    pub value: Result<HostValue, String>,
}

/// Ordered output from the owner, separate from immutable picture payloads.
#[derive(Debug)]
pub(crate) enum HostEvent {
    RunningSample(HostStatus),
    Frontend(FrontendEvent),
}

/// Messages routed to the user interface after host storage has been serviced.
#[derive(Debug)]
pub enum FrontendEvent {
    Reply(HostReply),
    StatusChanged(HostStatus),
    StorageFailure(StorageFailure),
    Shutdown(HostStatus),
    ReadMedia(ReadMedia),
    CompletedTrack(CompletedTrack),
    MountAccepted(MountAccepted),
    MountRetired(MountRetired),
    BindingRejected(DiskBindingId),
    MediaClockWarning {
        drive: usize,
        message: String,
    },
    #[cfg(not(target_arch = "wasm32"))]
    ReadRestoreRom(ReadRestoreRom),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriveStatus {
    pub connected: bool,
    pub inserted: bool,
    pub read_only: bool,
    pub write_source: bool,
    pub write_access: bool,
    pub write_failed: bool,
    pub activity_sequence: u64,
}

/// A native floppy log record produced by the worker.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) enum FloppyLogEntry {
    Failure(StorageFailure),
    ClockWarning { drive: usize, message: String },
}

/// What the storage owner established about the requested publication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageOutcome {
    NotPublished,
    Published,
    Unknown,
}

impl StorageOutcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotPublished => "The update did not reach storage.",
            Self::Published => "The update reached storage.",
            Self::Unknown => "Whether the update reached storage is unknown.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageFailure {
    pub operation: String,
    pub cause: String,
    pub outcome: StorageOutcome,
    pub space_exhausted: bool,
    pub drive: Option<usize>,
    pub medium: Option<String>,
}

impl StorageFailure {
    pub fn unpublished(operation: impl Into<String>, cause: impl Into<String>) -> Self {
        Self {
            operation: operation.into(),
            cause: cause.into(),
            outcome: StorageOutcome::NotPublished,
            space_exhausted: false,
            drive: None,
            medium: None,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_io(operation: impl Into<String>, error: std::io::Error) -> Self {
        let space_exhausted = error.kind() == std::io::ErrorKind::StorageFull;
        Self {
            space_exhausted,
            ..Self::unpublished(operation, error.to_string())
        }
    }
}

const STORAGE_REPORT_LIMIT: usize = 100;

#[derive(Debug, Default)]
pub struct StorageFailures {
    pub reports: std::collections::VecDeque<StorageFailure>,
}

impl StorageFailures {
    pub fn push(&mut self, failure: StorageFailure) {
        if self.reports.len() == STORAGE_REPORT_LIMIT {
            self.reports.pop_front();
        }
        self.reports.push_back(failure);
    }
}

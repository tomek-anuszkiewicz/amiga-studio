//! Owned commands and coherent results crossing the host machine-owner boundary.

use crate::machine_config::{DeviceKind, FLOPPY_DRIVE_COUNT};
pub use crate::media::DiskFile;
#[cfg(not(target_arch = "wasm32"))]
pub use crate::media::LibraryDiskLocation;
use crate::media::{MachineSetup, SourceImage, StartupDisk};
use crate::rtc_battery::RtcBattery;
use crate::save_metadata::{SaveAssociation, SaveDocumentReply, SaveDocumentRequest};
pub use crate::shared::storage::ClosedTrack;

#[cfg(not(target_arch = "wasm32"))]
mod studio;
#[cfg(not(target_arch = "wasm32"))]
pub use studio::{
    EditRegister, HistoryCommand, StudioCommand, StudioValue, ViewMode, MAX_INSPECTION_BYTES,
};

pub const HOST_QUEUE_CAPACITY: usize = 64;

#[derive(Debug)]
pub struct GameStartup {
    pub read_only: [bool; FLOPPY_DRIVE_COUNT],
    pub game_id: String,
    pub disks: [Option<StartupDisk>; FLOPPY_DRIVE_COUNT],
    pub disk_files: [Option<DiskFile>; FLOPPY_DRIVE_COUNT],
}

#[derive(Debug, Default)]
pub struct RestoreMedia {
    pub roms: Vec<SourceImage>,
    #[cfg(not(target_arch = "wasm32"))]
    pub rom_files: Vec<crate::media::RomFile>,
    #[cfg(target_arch = "wasm32")]
    pub saved_bases: Option<std::collections::BTreeMap<String, String>>,
    pub disks: Vec<(String, SourceImage)>,
    pub disk_files: Vec<(String, DiskFile)>,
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
        disk_files: [Option<DiskFile>; FLOPPY_DRIVE_COUNT],
        read_only: [bool; FLOPPY_DRIVE_COUNT],
    },
    MountDisk {
        read_only: bool,
        drive: usize,
        bytes: Option<Vec<u8>>,
        disk_id: Option<String>,
        name: Option<String>,
        file: Option<DiskFile>,
    },
    #[cfg(not(target_arch = "wasm32"))]
    MountLibraryDisk {
        drive: usize,
        game: LibraryDiskLocation,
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
        disk_files: Vec<(String, DiskFile)>,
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
        expected_adf: Option<Vec<u8>>,
    },
    #[cfg(all(not(target_arch = "wasm32"), feature = "native-app-tests"))]
    DiskSettlement {
        drive: usize,
        media_word_offsets: [Option<usize>; 2],
    },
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
        media_words: [Option<u32>; 2],
    },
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
    ReadMedia(crate::shared::storage::MediaReadJob),
    RunningSample(HostStatus),
    Frontend(FrontendEvent),
    ClosedTrack(ClosedTrack),
}

/// Messages routed to the user interface after host storage has been serviced.
#[derive(Debug)]
pub enum FrontendEvent {
    Reply(HostReply),
    StatusChanged(HostStatus),
    StorageFailure(StorageFailure),
    Shutdown(HostStatus),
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

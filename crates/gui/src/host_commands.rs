//! Owned commands and coherent results crossing the host machine-owner boundary.

#[cfg(not(target_arch = "wasm32"))]
mod studio;
#[cfg(not(target_arch = "wasm32"))]
pub use studio::{
    EditRegister, HistoryCommand, StudioCommand, StudioValue, ViewMode, MAX_INSPECTION_BYTES,
};

pub const HOST_QUEUE_CAPACITY: usize = 64;

#[derive(Debug)]
pub struct GameStartup {
    pub game_id: String,
    pub disks: [Option<save_state::launch::StartupDisk>; config::FLOPPY_DRIVE_COUNT],
    pub disk_files: [Option<DiskFile>; config::FLOPPY_DRIVE_COUNT],
}

/// An authorized source supplied by the frontend. Browser IDs name handles
/// owned by JavaScript on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskFile {
    #[cfg(not(target_arch = "wasm32"))]
    Native(std::path::PathBuf),
    #[cfg(target_arch = "wasm32")]
    Browser(u32),
}

#[derive(Debug, Default)]
pub struct RestoreMedia {
    #[cfg(not(target_arch = "wasm32"))]
    pub roms: Vec<save_state::SourceImage>,
    pub disks: Vec<(String, save_state::SourceImage)>,
    pub disk_files: Vec<(String, DiskFile)>,
    pub manual_assignments: [Option<String>; config::FLOPPY_DRIVE_COUNT],
}

#[derive(Debug)]
pub enum HostCommand {
    Run,
    Pause,
    #[cfg(feature = "fps-benchmark")]
    Fps(crate::session::FpsCommand),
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
        setup: save_state::launch::MachineSetup,
        association: save_state::SaveAssociation,
        rom_name: Option<String>,
        disk_names: [Option<String>; config::FLOPPY_DRIVE_COUNT],
        disk_files: [Option<DiskFile>; config::FLOPPY_DRIVE_COUNT],
    },
    MountDisk {
        drive: usize,
        bytes: Option<Vec<u8>>,
        disk_id: Option<String>,
        name: Option<String>,
        file: Option<DiskFile>,
    },
    SetDiskReadOnly {
        drive: usize,
        read_only: bool,
    },
    RetryDiskWrite {
        drive: usize,
    },
    DiscardDiskWrite {
        drive: usize,
    },
    #[cfg(not(target_arch = "wasm32"))]
    RelocateLibraryDisks {
        game_id: String,
        disk_files: Vec<(String, DiskFile)>,
    },
    ReconfigurePorts([save_state::launch::DeviceKind; 2]),
    #[cfg(not(target_arch = "wasm32"))]
    SaveSnapshot,
    #[cfg(not(target_arch = "wasm32"))]
    RestorePlayer {
        json: String,
        media: RestoreMedia,
        game_id: Option<String>,
        ports: [save_state::launch::DeviceKind; 2],
        resume: bool,
        start: bool,
    },
    #[cfg(not(target_arch = "wasm32"))]
    LoadPlayerQuick {
        json: String,
        media: RestoreMedia,
        game_id: String,
        ports: [save_state::launch::DeviceKind; 2],
    },
    QuickSave,
    QuickLoad {
        media: RestoreMedia,
        ports: [save_state::launch::DeviceKind; 2],
    },
    SupplyUtc(i64),
    LoadRtcBattery(rtc::RtcBattery),
    Shutdown,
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
    #[cfg(not(target_arch = "wasm32"))]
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
    #[cfg(feature = "fps-benchmark")]
    Fps(crate::session::FpsObservation),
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
    pub continuous_run: bool,
    pub pause_pending: bool,
    pub speed: f64,
    pub fps: f64,
    pub battery: rtc::RtcBattery,
    pub rtc_time: i64,
    pub shutdown: bool,
    pub halted: bool,
    pub stopped: bool,
    pub drive_reset_sequence: u64,
    pub drives: [DriveStatus; config::FLOPPY_DRIVE_COUNT],
    pub ports: [save_state::launch::DeviceKind; 2],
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

#[derive(Debug)]
pub enum HostValue {
    #[cfg(not(target_arch = "wasm32"))]
    MachineState(Box<machine_loop::A500State>),
    Done,
    Input(InputObservation),
    Execution {
        data_register: u32,
        memory_word: Option<u16>,
    },
    Drive {
        inserted: bool,
        tracks_match: Option<bool>,
    },
    #[cfg(feature = "fps-benchmark")]
    Fps(crate::session::FpsValue),
    #[cfg(not(target_arch = "wasm32"))]
    Studio(StudioValue),
    #[cfg(not(target_arch = "wasm32"))]
    Snapshot(String),
    PlayerRestored(save_state::SaveAssociation),
    PlayerReset([Option<String>; config::FLOPPY_DRIVE_COUNT]),
}

#[derive(Debug)]
pub struct HostReply {
    pub id: u64,
    pub status: HostStatus,
    pub value: Result<HostValue, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriveStatus {
    pub connected: bool,
    pub inserted: bool,
    pub read_only: bool,
    pub write_access: bool,
    pub write_conflict: bool,
    pub write_failed: bool,
    pub activity_sequence: u64,
}

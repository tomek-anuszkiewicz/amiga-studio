//! Owned commands and coherent results crossing the host machine-owner boundary.

use cpu::CpuState;
use serde::{Deserialize, Serialize};

pub const HOST_QUEUE_CAPACITY: usize = 64;
pub const MAX_INSPECTION_BYTES: usize = 4096;

/// Presentation and execution mode shared by the app and machine owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ViewMode {
    #[default]
    Developer,
    ScreenOnly,
}

/// CPU register selected by a host edit command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditRegister {
    D(usize),
    A(usize),
    PC,
    SR,
    USP,
    SSP,
}

#[derive(Debug)]
pub enum HistoryCommand {
    Backward,
    Forward,
    BackwardField,
    ForwardField,
    Live,
    Index(usize),
    Cck(u64),
    ToggleRecording,
    Capacity(usize),
}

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
    pub roms: Vec<save_state::SourceImage>,
    pub disks: Vec<(String, save_state::SourceImage)>,
    pub disk_files: Vec<(String, DiskFile)>,
    pub remap_manual_ids: bool,
    pub manual_assignments: [Option<String>; config::FLOPPY_DRIVE_COUNT],
    #[cfg(target_arch = "wasm32")]
    pub(crate) browser_selection_prefix: String,
}

#[derive(Debug)]
pub enum HostCommand {
    Run,
    Pause,
    StepInstruction,
    StepCck,
    StepField,
    StepLine,
    Slower,
    Faster,
    SwitchView(ViewMode),
    Reset,
    ResetWarm,
    ResetPlayer(Option<GameStartup>),
    ReadCpu,
    Inspect,
    Observe(HostObservation),
    History(HistoryCommand),
    ClearTrace,
    SetBreakpoints(debugger::BreakpointManager),
    SetMemoryBase(u32),
    ToggleStatusFlag(u16),
    ReadMemory {
        address: u32,
        length: usize,
    },
    WriteMemory {
        address: u32,
        bytes: Vec<u8>,
        restart_instruction: bool,
    },
    SetRegister {
        register: EditRegister,
        value: u32,
    },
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
    SaveSnapshot,
    RestorePlayer {
        json: String,
        media: RestoreMedia,
        game_id: Option<String>,
        ports: [save_state::launch::DeviceKind; 2],
        resume: bool,
        start: bool,
    },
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

impl HostCommand {
    pub(crate) fn studio_only(&self) -> bool {
        matches!(
            self,
            Self::Inspect
                | Self::StepInstruction
                | Self::StepCck
                | Self::StepField
                | Self::StepLine
                | Self::History(_)
                | Self::ClearTrace
                | Self::SetBreakpoints(_)
                | Self::SetMemoryBase(_)
                | Self::ToggleStatusFlag(_)
                | Self::ReadCpu
                | Self::ReadMemory { .. }
                | Self::WriteMemory { .. }
                | Self::SetRegister { .. }
        )
    }
}

#[derive(Debug)]
pub struct HostRequest {
    pub id: u64,
    pub generation: u64,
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
    #[cfg(feature = "game-fps-benchmark")]
    MixedSceneBoot,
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
    pub view: ViewMode,
    pub view_epoch: u64,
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
            view_epoch: self.view_epoch,
            command,
        }
    }

    pub fn gameplay_enabled(self) -> bool {
        self.continuous_run
            && !self.pause_pending
            && !self.switch_pending
            && !self.shutdown
            && !self.halted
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
    #[cfg(feature = "game-fps-benchmark")]
    MixedSceneBoot {
        signature_matches: bool,
        fields: u32,
        work_loops: u32,
        fault: u32,
    },
    Cpu(Box<CpuState>),
    Memory {
        address: u32,
        bytes: Vec<u8>,
    },
    Snapshot(String),
    PlayerRestored(save_state::SaveAssociation),
    PlayerReset([Option<String>; config::FLOPPY_DRIVE_COUNT]),
    Inspection(Box<crate::host_inspection::HostInspection>),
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

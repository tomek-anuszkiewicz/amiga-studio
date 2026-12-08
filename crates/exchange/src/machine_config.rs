//! Hardware selections that the frontend can send to the worker.

use serde::{Deserialize, Serialize};

pub const FLOPPY_DRIVE_COUNT: usize = config::FLOPPY_DRIVE_COUNT;
pub const KICKSTART_ROM_SIZE: usize = physical_memory::KICKSTART_ROM_SIZE;
pub const KICKSTART_BASE: u32 = config::address_map::KICKSTART_BASE;

pub fn validate_kickstart_size(size: usize) -> Result<(), String> {
    physical_memory::validate_kickstart_size(size).map_err(|error| error.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum A500Preset {
    Bare512k,
    Standard1Mb,
    ExpandedPowerUser,
}

impl A500Preset {
    fn into_core(self) -> config::A500Preset {
        match self {
            Self::Bare512k => config::A500Preset::Bare512k,
            Self::Standard1Mb => config::A500Preset::Standard1Mb,
            Self::ExpandedPowerUser => config::A500Preset::ExpandedPowerUser,
        }
    }

    pub(crate) fn from_core(preset: config::A500Preset) -> Self {
        match preset {
            config::A500Preset::Bare512k => Self::Bare512k,
            config::A500Preset::Standard1Mb => Self::Standard1Mb,
            config::A500Preset::ExpandedPowerUser => Self::ExpandedPowerUser,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoStandard {
    Pal,
    Ntsc,
}

impl VideoStandard {
    const fn into_core(self) -> config::VideoStandard {
        match self {
            Self::Pal => config::VideoStandard::Pal,
            Self::Ntsc => config::VideoStandard::Ntsc,
        }
    }

    pub(crate) const fn from_core(video: config::VideoStandard) -> Self {
        match video {
            config::VideoStandard::Pal => Self::Pal,
            config::VideoStandard::Ntsc => Self::Ntsc,
        }
    }

    pub const fn color_clock_hz(self) -> u32 {
        self.into_core().color_clock_hz()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachineConfig {
    pub preset: A500Preset,
    pub video: VideoStandard,
}

impl Default for MachineConfig {
    fn default() -> Self {
        let config = config::A500Config::default();
        Self {
            preset: A500Preset::from_core(config.active_preset()),
            video: VideoStandard::from_core(config.video_standard()),
        }
    }
}

impl MachineConfig {
    pub(crate) fn into_core(self) -> config::A500Config {
        config::A500Config::from_preset(self.preset.into_core(), self.video.into_core())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceKind {
    Disconnected,
    Mouse,
    Joystick,
}

impl DeviceKind {
    pub(crate) fn into_core(self) -> save_state::launch::DeviceKind {
        match self {
            Self::Disconnected => save_state::launch::DeviceKind::Disconnected,
            Self::Mouse => save_state::launch::DeviceKind::Mouse,
            Self::Joystick => save_state::launch::DeviceKind::Joystick,
        }
    }

    pub(crate) fn from_core(device: save_state::launch::DeviceKind) -> Self {
        match device {
            save_state::launch::DeviceKind::Disconnected => Self::Disconnected,
            save_state::launch::DeviceKind::Mouse => Self::Mouse,
            save_state::launch::DeviceKind::Joystick => Self::Joystick,
        }
    }
}

//! Convert dispatched protocol values to and from the machine save codec.

use crate::machine_config::DeviceKind;
use crate::media::{MachineSetup, SourceImage};
use crate::save_metadata::SaveAssociation;
#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
use crate::save_metadata::SaveStateHeader;

impl DeviceKind {
    pub(in crate::worker) fn into_core(self) -> save_state::launch::DeviceKind {
        match self {
            Self::Disconnected => save_state::launch::DeviceKind::Disconnected,
            Self::Mouse => save_state::launch::DeviceKind::Mouse,
            Self::Joystick => save_state::launch::DeviceKind::Joystick,
        }
    }

    pub(in crate::worker) fn from_core(device: save_state::launch::DeviceKind) -> Self {
        match device {
            save_state::launch::DeviceKind::Disconnected => Self::Disconnected,
            save_state::launch::DeviceKind::Mouse => Self::Mouse,
            save_state::launch::DeviceKind::Joystick => Self::Joystick,
        }
    }
}
impl SourceImage {
    pub(in crate::worker) fn into_core(self) -> save_state::SourceImage {
        save_state::SourceImage {
            name: self.name,
            bytes: self.bytes,
        }
    }
}

impl MachineSetup {
    pub(in crate::worker) fn into_core(self) -> save_state::launch::MachineSetup {
        save_state::launch::MachineSetup {
            config: self.config.into_core(),
            ports: self.ports.map(DeviceKind::into_core),
            drives: self.drives,
            rom: self.rom,
            disks: self.disks,
        }
    }
}
impl SaveAssociation {
    pub(in crate::worker) fn from_core(association: save_state::SaveAssociation) -> Self {
        Self {
            game_id: association.game_id,
            mounted: association.mounted,
        }
    }

    pub(in crate::worker) fn into_core(self) -> save_state::SaveAssociation {
        save_state::SaveAssociation {
            game_id: self.game_id,
            mounted: self.mounted,
        }
    }
}

#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
impl SaveStateHeader {
    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::worker) fn from_core(header: save_state::SaveStateHeader) -> Self {
        Self {
            timestamp: header.timestamp,
            screenshot_png: header.screenshot_png,
            association: SaveAssociation::from_core(header.association),
            read_only: header.read_only,
            description: header.description,
        }
    }

    #[cfg(all(
        not(target_arch = "wasm32"),
        any(test, feature = "native-test-observation")
    ))]
    pub(in crate::worker) fn into_core(self) -> save_state::SaveStateHeader {
        save_state::SaveStateHeader {
            timestamp: self.timestamp,
            screenshot_png: self.screenshot_png,
            association: self.association.into_core(),
            read_only: self.read_only,
            description: self.description,
        }
    }
}

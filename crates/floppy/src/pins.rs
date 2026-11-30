//! Motherboard-facing signal state for FloppyController.

use serde::{Deserialize, Serialize};

/// Incoming values retained until the next input sampling phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloppyInputs {
    pub control: u8,
    pub write_data_high: bool,
    pub write_enable_high: bool,
}

/// Origin of the read-data and INDEX levels on the drive connector.
#[derive(Debug, Clone, Copy)]
pub enum DiskSignalSource {
    SimulatedDrives { has_media: bool },
    ExternalConnector,
}

/// Delivered input levels and driven outputs, separate from device internals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloppyPins {
    pub incoming: Option<FloppyInputs>,
    /// Delivered CIA-B control levels, released high.
    pub control_input: u8,
    /// Raw connector disk data and active-low write gate, independent of host image buffers.
    pub read_data_high: bool,
    pub write_data_high: bool,
    pub write_enable_high: bool,
    /// Released/high INDEX output; deterministic drive endpoint, no media needed.
    pub index_high: bool,
}

impl Default for FloppyPins {
    fn default() -> Self {
        Self {
            incoming: None,
            control_input: u8::MAX,
            read_data_high: true,
            write_data_high: true,
            write_enable_high: true,
            index_high: true,
        }
    }
}

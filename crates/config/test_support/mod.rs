//! Observations for standalone Chip RAM benchmark cycles.

use super::ChipRamBus;

#[derive(Debug, PartialEq, Eq)]
pub enum ChipRamTransfer {
    Read(u32, u16),
    Write(u32, u16),
}

#[derive(Debug)]
pub(super) struct Observation<'a> {
    pub(super) transfer: &'a mut Option<ChipRamTransfer>,
    pub(super) suppress_write: Option<u32>,
}

impl<'a> ChipRamBus<'a> {
    /// Records the attempted word in a standalone benchmark cycle.
    pub fn observe(
        self,
        transfer: &'a mut Option<ChipRamTransfer>,
        suppress_write: Option<u32>,
    ) -> Self {
        Self {
            observation: Some(Observation {
                transfer,
                suppress_write,
            }),
            ..self
        }
    }
}

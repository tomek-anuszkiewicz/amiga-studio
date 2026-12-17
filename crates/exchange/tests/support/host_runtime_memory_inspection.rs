use super::MemoryInspection;
use machine_loop::memory_bus::MemoryState;

impl MemoryInspection {
    pub(crate) fn physical_memory(&self) -> &MemoryState {
        &self.0
    }
}

use super::MemoryInspection;
use physical_memory::PhysicalMemory;

impl MemoryInspection {
    pub(crate) fn physical_memory(&self) -> &PhysicalMemory {
        &self.0
    }
}

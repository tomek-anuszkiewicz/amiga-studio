//! Byte and big-endian word transfers in the CPU's 24-bit address space.

#[cfg(feature = "cpu-test-support")]
use crate::test_support::{RecordingBus, TestMemoryBus};
use crate::{MachineBus, MemoryState, MASK_PHYSICAL_ADDRESS};
use config::address_map::BANK_INDEX_SHIFT;

#[cfg(feature = "cpu-test-support")]
#[path = "../test_support/traced_bus.rs"]
mod traced_bus;

#[cfg(feature = "cpu-test-support")]
pub use traced_bus::{traced_cpu_bus, Transfer};

/// Result of a physical bus access attempt (read or write)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusResult<T> {
    /// Bus access was granted and completed successfully with data (or `()` for write)
    Ready(T),
    /// The attempt had no effect and the CPU must retry the same transfer phase.
    WaitState,
}

impl<T> BusResult<T> {
    /// Returns true if the bus access resulted in a wait state
    pub fn is_wait(&self) -> bool {
        matches!(self, BusResult::WaitState)
    }

    /// Returns true if the bus access completed successfully
    pub fn is_ready(&self) -> bool {
        matches!(self, BusResult::Ready(_))
    }

    /// Unwraps the value or returns a default fallback
    pub fn unwrap_or(self, default: T) -> T {
        match self {
            BusResult::Ready(val) => val,
            BusResult::WaitState => default,
        }
    }
}

/// Lends a CPU address space without exposing the underlying devices or storage.
#[derive(Debug)]
pub struct CpuBus<'a> {
    target: Target<'a>,
}

#[derive(Debug)]
enum Target<'a> {
    Machine(&'a mut MachineBus),
    Memory(&'a mut MemoryState),
    #[cfg(feature = "cpu-test-support")]
    Standalone(&'a mut TestMemoryBus),
    #[cfg(feature = "cpu-test-support")]
    Recording(&'a mut RecordingBus),
    #[cfg(feature = "cpu-test-support")]
    Traced(traced_bus::TracedBus<'a>),
}

impl<'a> CpuBus<'a> {
    pub(crate) fn machine(bus: &'a mut MachineBus) -> Self {
        Self {
            target: Target::Machine(bus),
        }
    }

    pub(crate) fn from_memory(memory: &'a mut MemoryState) -> Self {
        Self {
            target: Target::Memory(memory),
        }
    }

    #[cfg(feature = "cpu-test-support")]
    pub(crate) fn standalone(memory: &'a mut TestMemoryBus) -> Self {
        Self {
            target: Target::Standalone(memory),
        }
    }

    #[cfg(feature = "cpu-test-support")]
    pub(crate) fn recording(bus: &'a mut RecordingBus) -> Self {
        Self {
            target: Target::Recording(bus),
        }
    }

    pub fn read_byte(&mut self, address: u32) -> BusResult<u8> {
        match &mut self.target {
            Target::Machine(bus) => bus.read_byte(address),
            Target::Memory(bus) => bus.read_byte(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Standalone(bus) => bus.read_byte(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Recording(bus) => bus.read_byte(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Traced(bus) => bus.read_byte(address),
        }
    }

    pub fn read_word(&mut self, address: u32) -> BusResult<u16> {
        match &mut self.target {
            Target::Machine(bus) => bus.read_word(address),
            Target::Memory(bus) => bus.read_word(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Standalone(bus) => bus.read_word(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Recording(bus) => bus.read_word(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Traced(bus) => bus.read_word(address),
        }
    }

    pub fn write_byte(&mut self, address: u32, value: u8) -> BusResult<()> {
        match &mut self.target {
            Target::Machine(bus) => bus.write_byte(address, value),
            Target::Memory(bus) => bus.write_byte(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Standalone(bus) => bus.write_byte(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Recording(bus) => bus.write_byte(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Traced(bus) => bus.write_byte(address, value),
        }
    }

    pub fn write_word(&mut self, address: u32, value: u16) -> BusResult<()> {
        match &mut self.target {
            Target::Machine(bus) => bus.write_word(address, value),
            Target::Memory(bus) => bus.write_word(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Standalone(bus) => bus.write_word(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Recording(bus) => bus.write_word(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Traced(bus) => bus.write_word(address, value),
        }
    }

    pub fn write_tas_byte(&mut self, address: u32, value: u8) -> BusResult<()> {
        match &mut self.target {
            Target::Machine(bus) => bus.write_tas_byte(address, value),
            Target::Memory(bus) => bus.write_byte(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Standalone(bus) => bus.write_byte(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Recording(bus) => bus.write_byte(address, value),
            #[cfg(feature = "cpu-test-support")]
            Target::Traced(bus) => bus.write_byte(address, value),
        }
    }

    pub fn read_word_untimed(&self, address: u32) -> u16 {
        match &self.target {
            Target::Machine(bus) => bus.read_word_debug(address),
            Target::Memory(bus) => bus.read_word_debug(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Standalone(bus) => bus.read_word_untimed(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Recording(bus) => bus.read_word_untimed(address),
            #[cfg(feature = "cpu-test-support")]
            Target::Traced(bus) => bus.read_word_untimed(address),
        }
    }
}

impl MachineBus {
    fn read_byte(&mut self, address: u32) -> BusResult<u8> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let bank = (address >> BANK_INDEX_SHIFT) as usize;
        let (result, shared_wait) = (self.banks[bank].read_byte)(self, address);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn read_word(&mut self, address: u32) -> BusResult<u16> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let bank = (address >> BANK_INDEX_SHIFT) as usize;
        let (result, shared_wait) = (self.banks[bank].read_word)(self, address);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn write_byte(&mut self, address: u32, value: u8) -> BusResult<()> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let bank = (address >> BANK_INDEX_SHIFT) as usize;
        let (result, shared_wait) = (self.banks[bank].write_byte)(self, address, value);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn write_tas_byte(&mut self, address: u32, value: u8) -> BusResult<()> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let bank = (address >> BANK_INDEX_SHIFT) as usize;
        let (result, shared_wait) = (self.banks[bank].write_tas_byte)(self, address, value);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }

    fn write_word(&mut self, address: u32, value: u16) -> BusResult<()> {
        let address = address & MASK_PHYSICAL_ADDRESS;
        let bank = (address >> BANK_INDEX_SHIFT) as usize;
        let (result, shared_wait) = (self.banks[bank].write_word)(self, address, value);
        self.agnus.dma.receive_cpu_bus_wait(shared_wait);
        result
    }
}

//! Transfer contract shared by the CPU and its address space.

/// Significant bits on the external CPU address bus.
pub const MASK_PHYSICAL_ADDRESS: u32 = 0x00FF_FFFF;
pub const MASK_WORD_ADDRESS: u32 = MASK_PHYSICAL_ADDRESS & !1;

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

/// Byte and big-endian word transfers in the CPU's 24-bit address space.
///
/// The live board and standalone instruction fixtures implement this contract.
pub trait CpuBus {
    /// Reads a single byte from the 24-bit address space
    fn read_byte(&mut self, addr: u32) -> BusResult<u8>;

    /// Reads a 16-bit word from the 24-bit address space (must be even address)
    fn read_word(&mut self, addr: u32) -> BusResult<u16>;

    /// Writes a single byte to the 24-bit address space
    fn write_byte(&mut self, addr: u32, val: u8) -> BusResult<()>;

    /// TAS write phase within a read-modify-write cycle. Generic backplanes
    /// accept the byte; a platform bus may suppress it for its memory controller.
    fn write_tas_byte(&mut self, addr: u32, val: u8) -> BusResult<()> {
        self.write_byte(addr, val)
    }

    /// Writes a 16-bit word to the 24-bit address space (must be even address)
    fn write_word(&mut self, addr: u32, val: u16) -> BusResult<()>;

    /// Reads a word for reset or prefetch setup without advancing time or causing side effects.
    fn read_word_untimed(&self, addr: u32) -> u16;
}

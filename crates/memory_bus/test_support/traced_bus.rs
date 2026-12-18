//! Transfers observed while testing CPU continuation at each clock boundary.

use super::{BusResult, CpuBus, Target};
use crate::MemoryState;

pub type Transfer = (u64, u32, bool, u16, bool);

pub fn traced_cpu_bus<'a>(
    memory: &'a mut MemoryState,
    cck: u64,
    trace: &'a mut Vec<Transfer>,
) -> CpuBus<'a> {
    CpuBus {
        target: Target::Traced(TracedBus { memory, cck, trace }),
    }
}

#[derive(Debug)]
pub(super) struct TracedBus<'a> {
    memory: &'a mut MemoryState,
    cck: u64,
    trace: &'a mut Vec<Transfer>,
}

impl TracedBus<'_> {
    fn wait(&self) -> bool {
        self.cck % 7 == 0 || self.cck % 7 == 1
    }

    pub fn read_byte(&mut self, addr: u32) -> BusResult<u8> {
        let value = self.memory.read_byte_debug(addr);
        let wait = self.wait();
        self.trace
            .push((self.cck, addr, false, u16::from(value), wait));
        if wait {
            BusResult::WaitState
        } else {
            BusResult::Ready(value)
        }
    }
    pub fn read_word(&mut self, addr: u32) -> BusResult<u16> {
        let value = self.memory.read_word_debug(addr);
        let wait = self.wait();
        self.trace.push((self.cck, addr, false, value, wait));
        if wait {
            BusResult::WaitState
        } else {
            BusResult::Ready(value)
        }
    }
    pub fn write_byte(&mut self, addr: u32, value: u8) -> BusResult<()> {
        let wait = self.wait();
        self.trace
            .push((self.cck, addr, true, u16::from(value), wait));
        if wait {
            BusResult::WaitState
        } else {
            self.memory.write_byte_debug(addr, value);
            BusResult::Ready(())
        }
    }
    pub fn write_word(&mut self, addr: u32, value: u16) -> BusResult<()> {
        let wait = self.wait();
        self.trace.push((self.cck, addr, true, value, wait));
        if wait {
            BusResult::WaitState
        } else {
            self.memory.write_word_debug(addr, value);
            BusResult::Ready(())
        }
    }
    pub fn read_word_untimed(&self, addr: u32) -> u16 {
        self.memory.read_word_debug(addr)
    }
}

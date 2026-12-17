//! Scripted refusals and transfer observations for CPU tests.

use crate::BusResult;
use crate::{CpuBus, MemoryState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ReadByte(u32),
    ReadWord(u32),
    WriteByte(u32, u8),
    WriteWord(u32, u16),
}

#[derive(Debug)]
pub struct Attempt {
    pub access: Access,
    pub ready: bool,
}

#[derive(Debug)]
pub struct RecordingBus {
    pub memory: MemoryState,
    pub attempts: Vec<Attempt>,
    pub refusals: u64,
    script: Vec<(Access, usize)>,
    completed: usize,
    remaining: usize,
}

impl RecordingBus {
    pub fn new(memory: MemoryState, script: Vec<(Access, usize)>) -> Self {
        let remaining = script.first().map_or(0, |entry| entry.1);
        Self {
            memory,
            attempts: Vec::new(),
            refusals: 0,
            script,
            completed: 0,
            remaining,
        }
    }

    fn accept(&mut self, access: Access) -> bool {
        let Some(expected) = self.script.get(self.completed) else {
            config::fatal_emulation_error(format_args!("unexpected bus access"));
        };
        assert_eq!(access, expected.0, "transfer identity/order changed");
        let ready = self.remaining == 0;
        self.attempts.push(Attempt { access, ready });
        if ready {
            self.completed += 1;
            self.remaining = self.script.get(self.completed).map_or(0, |entry| entry.1);
        } else {
            self.remaining -= 1;
            self.refusals += 1;
        }
        ready
    }

    pub fn completed(&self) -> usize {
        self.completed
    }

    pub fn assert_complete(&self) {
        assert_eq!(
            self.completed,
            self.script.len(),
            "unconsumed transfer script"
        );
        assert_eq!(
            self.refusals,
            self.script.iter().map(|entry| entry.1 as u64).sum::<u64>()
        );
        assert_eq!(
            self.attempts.iter().filter(|attempt| attempt.ready).count(),
            self.script.len()
        );
    }
}

impl RecordingBus {
    pub fn cpu_bus(&mut self) -> CpuBus<'_> {
        CpuBus::recording(self)
    }

    pub fn read_byte(&mut self, addr: u32) -> BusResult<u8> {
        if self.accept(Access::ReadByte(addr)) {
            self.memory.read_byte(addr)
        } else {
            BusResult::WaitState
        }
    }

    pub fn read_word(&mut self, addr: u32) -> BusResult<u16> {
        if self.accept(Access::ReadWord(addr)) {
            self.memory.read_word(addr)
        } else {
            BusResult::WaitState
        }
    }

    pub fn write_byte(&mut self, addr: u32, data: u8) -> BusResult<()> {
        if self.accept(Access::WriteByte(addr, data)) {
            self.memory.write_byte(addr, data)
        } else {
            BusResult::WaitState
        }
    }

    pub fn write_word(&mut self, addr: u32, data: u16) -> BusResult<()> {
        if self.accept(Access::WriteWord(addr, data)) {
            self.memory.write_word(addr, data)
        } else {
            BusResult::WaitState
        }
    }

    pub fn read_word_untimed(&self, addr: u32) -> u16 {
        self.memory.read_word_debug(addr)
    }
}

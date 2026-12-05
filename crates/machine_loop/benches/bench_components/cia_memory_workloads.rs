//! CIA timer workloads and Chip RAM transfers through the physical store and CPU bus.

mod chip_ram;
mod router;
mod timers;

use super::measurement::{Options, Report};
use physical_memory::{PhysicalMemory, CHIP_RAM_SIZE_512K};

pub const CASES: &[&str] = &[
    timers::STOPPED,
    timers::CASCADE,
    chip_ram::CONTIGUOUS,
    chip_ram::STRIDE,
    router::READY,
    router::CONTENTION,
];

pub fn run(case: &str, options: &Options) -> Result<Report, String> {
    match case {
        timers::STOPPED => timers::run(options, false),
        timers::CASCADE => timers::run(options, true),
        chip_ram::CONTIGUOUS => chip_ram::run(options, false),
        chip_ram::STRIDE => chip_ram::run(options, true),
        router::READY => router::run(options, false),
        router::CONTENTION => router::run(options, true),
        _ => Err(format!("unknown CIA or memory workload {case}")),
    }
}

const GUARD: u8 = 0xa6;
const GUARD_BYTES: usize = 16;
const DIGEST_START: u64 = 0xcbf2_9ce4_8422_2325;

fn extend_digest(digest: u64, value: u16) -> u64 {
    (digest ^ u64::from(value)).wrapping_mul(0x0100_0000_01b3)
}

/// A guarded RAM range with zero-filled memory on either side.
struct RamImage {
    start: usize,
    initial: Vec<u8>,
    expected: Vec<u8>,
}

impl RamImage {
    fn new(start: usize, data_bytes: usize) -> Self {
        let start = start - GUARD_BYTES;
        let initial = vec![GUARD; data_bytes + 2 * GUARD_BYTES];
        let mut expected = vec![0; CHIP_RAM_SIZE_512K];
        expected[start..start + initial.len()].copy_from_slice(&initial);
        Self {
            start,
            initial,
            expected,
        }
    }

    fn expect_word(&mut self, address: usize, value: u16) {
        self.expected[address..address + 2].copy_from_slice(&value.to_be_bytes());
    }

    fn initialize(&self, memory: &mut PhysicalMemory) -> Result<(), String> {
        let initialized = memory
            .write_bytes_debug(self.start as u32, &self.initial)
            .map_err(|error| error.to_string())?;
        if initialized != self.initial.len() {
            return Err(format!(
                "loaded {initialized} bytes into the Chip RAM fixture"
            ));
        }
        Ok(())
    }

    fn verify(&self, memory: &PhysicalMemory) -> Result<(), String> {
        let (chip_ram, _, _, _) = memory.storage();
        if chip_ram != &self.expected {
            if let Some((address, (actual, expected))) = chip_ram
                .iter()
                .zip(&self.expected)
                .enumerate()
                .find(|(_, (actual, expected))| actual != expected)
            {
                return Err(format!(
                    "Chip RAM byte at {address:#08x} is {actual:#04x}, expected {expected:#04x}"
                ));
            }
            return Err(format!("unexpected Chip RAM size {}", chip_ram.len()));
        }
        Ok(())
    }
}

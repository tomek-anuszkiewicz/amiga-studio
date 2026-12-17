use super::super::measurement::{measure, Options, Report, Workload};
use super::{extend_digest, RamImage, DIGEST_START, GUARD, GUARD_BYTES};
use agnus::Agnus;
use cia::Cia;
use config::chip_ram::ChipRamAccess;
use config::cpu_bus::{BusResult, CpuBus};
use denise::{Denise, DeniseModel};
use memory_bus::{build_cpu_bank_map, CpuBankMap, MemoryBus};
use paula::Paula;
use physical_memory::{A500Config, MemoryBank, PhysicalMemory, VideoStandard};
use rtc::RtcMsm6242b;
use serde_json::{json, Value};

pub(super) const READY: &str = "MEM-02-ready";
pub(super) const CONTENTION: &str = "MEM-02-contention";

// Keep every address in bank $01 while exercising both byte lanes of each word.
const START: usize = 0x12000;
const WORDS: usize = 1023;
const OPERATIONS_PER_WORD: usize = 7;
const INITIAL_WORD: u16 = u16::from_be_bytes([GUARD, GUARD]);

struct Motherboard {
    memory: PhysicalMemory,
    banks: CpuBankMap,
    agnus: Agnus,
    denise: Denise,
    paula: Paula,
    cia_a: Cia,
    cia_b: Cia,
    rtc: RtcMsm6242b,
}

impl Motherboard {
    fn prepare(image: &RamImage) -> Result<Self, String> {
        let config = A500Config::bare_512k(VideoStandard::Pal);
        let mut memory = PhysicalMemory::from_config(config.clone());
        memory.map_chip_ram_to_low_memory();
        image.initialize(&mut memory)?;
        let banks = build_cpu_bank_map(&memory);
        if banks[START >> 16].kind != MemoryBank::ChipRam {
            return Err("the CPU router workload requires Chip RAM in bank $01".to_owned());
        }
        Ok(Self {
            memory,
            banks,
            agnus: Agnus::new(config.agnus_model()),
            denise: Denise::new(DeniseModel::Ocs8362),
            paula: Paula::new(VideoStandard::Pal),
            cia_a: Cia::new(),
            cia_b: Cia::new(),
            rtc: RtcMsm6242b::new(config.rtc()),
        })
    }

    fn router(&mut self) -> MemoryBus<'_> {
        MemoryBus {
            mem: &mut self.memory,
            banks: &mut self.banks,
            agnus: &mut self.agnus,
            denise: &mut self.denise,
            paula: &mut self.paula,
            cia_a: &mut self.cia_a,
            cia_b: &mut self.cia_b,
            rtc: &mut self.rtc,
        }
    }
}

enum Access {
    ReadByte(u32),
    ReadWord(u32),
    WriteByte(u32, u8),
    WriteWord(u32, u16),
}

impl Access {
    fn attempt(&self, bus: &mut MemoryBus<'_>) -> BusResult<Option<u16>> {
        let value = match *self {
            Self::ReadByte(address) => match bus.read_byte(address) {
                BusResult::Ready(byte) => Some(u16::from(byte)),
                BusResult::WaitState => return BusResult::WaitState,
            },
            Self::ReadWord(address) => match bus.read_word(address) {
                BusResult::Ready(word) => Some(word),
                BusResult::WaitState => return BusResult::WaitState,
            },
            Self::WriteByte(address, byte) => {
                if bus.write_byte(address, byte).is_wait() {
                    return BusResult::WaitState;
                }
                None
            }
            Self::WriteWord(address, word) => {
                if bus.write_word(address, word).is_wait() {
                    return BusResult::WaitState;
                }
                None
            }
        };
        BusResult::Ready(value)
    }
}

struct Transaction {
    access: Access,
    word_address: u32,
    before: u16,
    after: u16,
    read_value: Option<u16>,
    denials: usize,
}

fn script(image: &mut RamImage) -> Vec<Transaction> {
    let mut transactions = Vec::with_capacity(WORDS * OPERATIONS_PER_WORD);
    for index in 0..WORDS {
        let word_address = (START + index * 2) as u32;
        let word = (index as u16).wrapping_mul(7103).wrapping_add(0x15c9);
        let [high, low] = word.to_be_bytes();
        let (even, odd) = (high ^ 0x5a, low ^ 0xc3);
        let after_even = u16::from_be_bytes([even, low]);
        let final_word = u16::from_be_bytes([even, odd]);
        image.expect_word(word_address as usize, final_word);
        let steps = [
            (
                Access::WriteWord(word_address, word),
                INITIAL_WORD,
                word,
                None,
            ),
            (Access::ReadWord(word_address), word, word, Some(word)),
            (
                Access::WriteByte(word_address, even),
                word,
                after_even,
                None,
            ),
            (
                Access::WriteByte(word_address + 1, odd),
                after_even,
                final_word,
                None,
            ),
            (
                Access::ReadByte(word_address),
                final_word,
                final_word,
                Some(u16::from(even)),
            ),
            (
                Access::ReadByte(word_address + 1),
                final_word,
                final_word,
                Some(u16::from(odd)),
            ),
            (
                Access::ReadWord(word_address),
                final_word,
                final_word,
                Some(final_word),
            ),
        ];
        transactions.extend(steps.into_iter().enumerate().map(
            |(ordinal, (access, before, after, read_value))| Transaction {
                access,
                word_address,
                before,
                after,
                read_value,
                denials: (index + ordinal) % 3,
            },
        ));
    }
    transactions
}

struct Work {
    reads: usize,
    writes: usize,
    waits: usize,
    read_digest: u64,
}

impl Work {
    fn attempts(&self) -> usize {
        self.reads + self.writes + self.waits
    }

    fn observation(&self) -> Value {
        json!({
            "units": self.reads + self.writes,
            "ccks": self.attempts(),
            "reads": self.reads,
            "writes": self.writes,
            "waits": self.waits,
            "read_digest": self.read_digest,
        })
    }
}

fn transfer(
    board: &mut Motherboard,
    transactions: &[Transaction],
    contention: bool,
    mut observe: impl FnMut(
        &mut MemoryBus<'_>,
        usize,
        &Transaction,
        BusResult<Option<u16>>,
    ) -> Result<(), String>,
) -> Result<Work, String> {
    let mut bus = board.router();
    let mut work = Work {
        reads: 0,
        writes: 0,
        waits: 0,
        read_digest: DIGEST_START,
    };
    for transaction in transactions {
        let denials = transaction.denials * usize::from(contention);
        for attempt in 0..=denials {
            let blocked = attempt < denials;
            bus.mem.chip_ram_blocked = blocked;
            let result = transaction.access.attempt(&mut bus);
            match (blocked, result) {
                (true, BusResult::WaitState) => work.waits += 1,
                (false, BusResult::Ready(Some(value))) => {
                    work.reads += 1;
                    work.read_digest = extend_digest(work.read_digest, value);
                }
                (false, BusResult::Ready(None)) => work.writes += 1,
                _ => {
                    return Err(format!(
                        "CPU bus returned {result:?} at CCK {} with contention {blocked}",
                        work.attempts() + 1
                    ));
                }
            }
            observe(&mut bus, work.attempts(), transaction, result)?;
        }
    }
    Ok(work)
}

fn verify_attempt(
    bus: &mut MemoryBus<'_>,
    cck: usize,
    transaction: &Transaction,
    result: BusResult<Option<u16>>,
) -> Result<(), String> {
    let waiting = result.is_wait();
    let expected_request = u8::from(waiting);
    let expected_word = if waiting {
        transaction.before
    } else {
        transaction.after
    };
    if bus.mem.read_chip_word_debug(transaction.word_address) != expected_word
        || bus.agnus.dma.cpu_request_pending != waiting
        || bus.agnus.dma.cpu_starvation_counter != expected_request
    {
        return Err(format!("CPU bus side effect mismatch at CCK {cck}"));
    }
    match result {
        BusResult::Ready(value) if value != transaction.read_value => {
            return Err(format!("CPU bus read value mismatch at CCK {cck}"));
        }
        BusResult::WaitState => {
            // A denied CPU operation leaves the physical slot available to DMA.
            let guard_address = (START - GUARD_BYTES) as u32;
            if bus.mem.chip_ram_for_dma().read_chip_word(guard_address) != INITIAL_WORD {
                return Err(format!("DMA read of the guard failed at CCK {cck}"));
            }
        }
        BusResult::Ready(_) => {}
    }
    Ok(())
}

pub(super) fn run(options: &Options, contention: bool) -> Result<Report, String> {
    let mut image = RamImage::new(START, 2 * WORDS);
    let transactions = script(&mut image);
    let mut replay = Motherboard::prepare(&image)?;
    let replay_end = transfer(&mut replay, &transactions, contention, verify_attempt)?;
    image.verify(&replay.memory)?;

    let read_digest = transactions
        .iter()
        .filter_map(|transaction| transaction.read_value)
        .fold(DIGEST_START, extend_digest);
    let units = WORDS * OPERATIONS_PER_WORD;
    // Each operation has one denial on average across the repeating 0, 1, 2 schedule.
    let waits = if contention { units } else { 0 };
    let expected = Work {
        reads: 4 * WORDS,
        writes: 3 * WORDS,
        waits,
        read_digest,
    }
    .observation();
    if replay_end.observation() != expected {
        return Err("CPU bus replay did not complete the prescribed transfers".to_owned());
    }
    measure(
        options,
        Workload {
            id: if contention { CONTENTION } else { READY },
            fixture: if contention {
                "CPU bus, Chip RAM bank $01, words and both byte lanes, scripted waits and retries"
            } else {
                "CPU bus, Chip RAM bank $01, words and both byte lanes, ready on every attempt"
            },
            unit: "completed_transfer",
            expected: expected.clone(),
        },
        || Motherboard::prepare(&image),
        |board| transfer(board, &transactions, contention, |_, _, _, _| Ok(())),
        |board, work| {
            image.verify(&board.memory)?;
            let actual = work.observation();
            if actual != expected || board.agnus.dma.cpu_request_pending {
                return Err(format!("CPU bus work was {actual}, expected {expected}"));
            }
            Ok(actual)
        },
    )
}

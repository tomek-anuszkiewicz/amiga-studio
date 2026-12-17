use agnus::blitter::Blitter;
use agnus::copper::{Copper, CopperState};
use config::chip_ram::ChipRamTransfer as Transfer;

#[path = "bench_agnus_blitter_line.rs"]
mod bench_agnus_blitter_line;
#[path = "../../test_support/chip_ram.rs"]
mod chip_ram;

use bench_agnus_blitter_line::{Line, LINE_PIXELS, LINE_RAM_BYTES};
use chip_ram::TestChipRam;

const RAM_BYTES: usize = 0x2000;
const MULTI_SOURCE_RAM_BYTES: usize = 0x4000;
const SENTINEL: u8 = 0x6d;
const SOURCE: u32 = 0x0200;
const SOURCE_B: u32 = 0x1800;
const SOURCE_C: u32 = 0x2800;
const DESTINATION: u32 = 0x1000;
const WIDTH_WORDS: usize = 8;
const ROWS: usize = 128;
const BLIT_WORDS: usize = WIDTH_WORDS * ROWS;
const MOVE_COUNT: usize = 512;
const LIST: u32 = 0x0400;

// Every row starts with the plan's carry-clear example and ends with carry
// set. The second boundary after that first word closes a span in the next
// word. Alternate the edge positions so a repeated row changes the result.
const EDGE_ROWS: [[u16; WIDTH_WORDS]; 2] = [
    [0x2418, 0x8000, 0x0008, 0x0100, 0, 0, 0x0004, 0x0020],
    [0x2418, 0x2000, 0x0010, 0, 0x0080, 0, 0x4000, 0x0002],
];
const INCLUSIVE_ROWS: [[u16; WIDTH_WORDS]; 2] = [
    [
        0x3c18, 0x8000, 0x000f, 0xff00, 0xffff, 0xffff, 0x0007, 0xffe0,
    ],
    [0x3c18, 0xe000, 0x001f, 0, 0xff80, 0xffff, 0x7fff, 0xfffe],
];
const EXCLUSIVE_ROWS: [[u16; WIDTH_WORDS]; 2] = [
    [
        0x1c08, 0x8000, 0x0007, 0xff00, 0xffff, 0xffff, 0x0003, 0xffe0,
    ],
    [0x1c08, 0xe000, 0x000f, 0, 0xff80, 0xffff, 0x3fff, 0xfffe],
];
const HELD_WORD: u16 = 0xa55a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Constant,
    Xor,
    MaskedCopy,
    InclusiveFill,
    ExclusiveFill,
    XorFill,
    MaskedFill,
    LineDownRight,
    LineUpLeft,
    CopperMoves,
}

impl Case {
    pub const ALL: [Self; 10] = [
        Self::Constant,
        Self::Xor,
        Self::MaskedCopy,
        Self::InclusiveFill,
        Self::ExclusiveFill,
        Self::XorFill,
        Self::MaskedFill,
        Self::LineDownRight,
        Self::LineUpLeft,
        Self::CopperMoves,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Constant => "BLT-01",
            Self::Xor => "BLT-02",
            Self::MaskedCopy => "BLT-03",
            Self::InclusiveFill => "BLT-04-inclusive",
            Self::ExclusiveFill => "BLT-04-exclusive",
            Self::XorFill => "BLT-05",
            Self::MaskedFill => "BLT-06",
            Self::LineDownRight => "BLT-07-down-right",
            Self::LineUpLeft => "BLT-07-up-left",
            Self::CopperMoves => "COP-01",
        }
    }

    pub fn variant(self) -> &'static str {
        match self {
            Self::Constant => "held-a",
            Self::Xor => "xor",
            Self::MaskedCopy => "masked-copy",
            Self::InclusiveFill => "inclusive",
            Self::ExclusiveFill => "exclusive",
            Self::XorFill => "xor-inclusive",
            Self::MaskedFill => "masked-copy-inclusive",
            Self::LineDownRight => "horizontal-down-right",
            Self::LineUpLeft => "vertical-up-left",
            Self::CopperMoves => "palette-moves",
        }
    }

    pub fn fixture_id(self) -> &'static str {
        match self {
            Self::Constant => "blitter-held-a-8x128-v1",
            Self::Xor => "blitter-xor-8x128-v2",
            Self::MaskedCopy => "blitter-masked-copy-8x128-v2",
            Self::InclusiveFill => "blitter-edge-fill-8x128-inclusive-v1",
            Self::ExclusiveFill => "blitter-edge-fill-8x128-exclusive-v1",
            Self::XorFill => "blitter-xor-fill-8x128-v1",
            Self::MaskedFill => "blitter-masked-fill-8x128-v1",
            Self::LineDownRight => "blitter-line-down-right-449-v1",
            Self::LineUpLeft => "blitter-line-up-left-449-v1",
            Self::CopperMoves => "copper-palette-moves-512-v1",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::CopperMoves => "move",
            Self::LineDownRight | Self::LineUpLeft => "line_pixel",
            _ => "destination_word",
        }
    }

    fn descends(self) -> bool {
        matches!(
            self,
            Self::Xor
                | Self::MaskedCopy
                | Self::InclusiveFill
                | Self::ExclusiveFill
                | Self::XorFill
                | Self::MaskedFill
        )
    }

    fn line(self) -> Option<Line> {
        match self {
            Self::LineDownRight => Some(Line::DOWN_RIGHT),
            Self::LineUpLeft => Some(Line::UP_LEFT),
            _ => None,
        }
    }

    fn block_sources(self) -> &'static [u32] {
        match self {
            Self::InclusiveFill | Self::ExclusiveFill => &[SOURCE],
            Self::Xor | Self::XorFill => &[SOURCE, SOURCE_C],
            Self::MaskedCopy | Self::MaskedFill => &[SOURCE, SOURCE_B, SOURCE_C],
            _ => &[],
        }
    }

    pub fn expected_work(self) -> Work {
        match self {
            Self::Constant => Work {
                units: BLIT_WORDS,
                ccks: 2 * BLIT_WORDS + 2,
                reads: 0,
                writes: BLIT_WORDS,
                moves: 0,
            },
            Self::InclusiveFill | Self::ExclusiveFill => Work {
                units: BLIT_WORDS,
                ccks: 3 * BLIT_WORDS + 2,
                reads: BLIT_WORDS,
                writes: BLIT_WORDS,
                moves: 0,
            },
            Self::Xor | Self::XorFill => Work {
                units: BLIT_WORDS,
                ccks: 3 * BLIT_WORDS + 2,
                reads: 2 * BLIT_WORDS,
                writes: BLIT_WORDS,
                moves: 0,
            },
            Self::MaskedCopy | Self::MaskedFill => Work {
                units: BLIT_WORDS,
                ccks: 4 * BLIT_WORDS + 2,
                reads: 3 * BLIT_WORDS,
                writes: BLIT_WORDS,
                moves: 0,
            },
            Self::LineDownRight | Self::LineUpLeft => Work {
                units: LINE_PIXELS,
                ccks: 4 * LINE_PIXELS + 1,
                reads: LINE_PIXELS,
                writes: LINE_PIXELS,
                moves: 0,
            },
            Self::CopperMoves => Work {
                units: MOVE_COUNT,
                ccks: 0,
                reads: 2 * MOVE_COUNT,
                writes: 0,
                moves: MOVE_COUNT,
            },
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct Work {
    pub units: usize,
    pub ccks: usize,
    pub reads: usize,
    pub writes: usize,
    pub moves: usize,
}

impl std::ops::AddAssign for Work {
    fn add_assign(&mut self, rhs: Self) {
        self.units += rhs.units;
        self.ccks += rhs.ccks;
        self.reads += rhs.reads;
        self.writes += rhs.writes;
        self.moves += rhs.moves;
    }
}

#[derive(Debug, Clone)]
enum Engine {
    Blitter(Blitter),
    Copper(Copper),
}

#[derive(Debug, PartialEq, Eq)]
struct Move {
    fetches: usize,
    register: u16,
    value: u16,
}

trait Observe {
    fn read(&mut self, _transfer: Transfer, _cck: usize) {}

    fn write(&mut self, _address: u32, _value: u16, _cck: usize) {}
    fn suppressed_write(&self, _cck: usize) -> Option<u32> {
        None
    }

    fn blitter_step(&mut self, _blitter: &Blitter) {}
}

impl Observe for () {}

#[derive(Debug, Default)]
struct Trace {
    transfers: Vec<Transfer>,
    transfer_ccks: Vec<usize>,
    early_irq: bool,
    drop_write_at: Option<(u32, usize)>,
}

impl Observe for Trace {
    fn read(&mut self, transfer: Transfer, cck: usize) {
        self.transfers.push(transfer);
        self.transfer_ccks.push(cck);
    }

    fn write(&mut self, address: u32, value: u16, cck: usize) {
        self.transfers.push(Transfer::Write(address, value));
        self.transfer_ccks.push(cck);
    }

    fn suppressed_write(&self, cck: usize) -> Option<u32> {
        self.drop_write_at
            .filter(|&(_, clock)| clock == cck)
            .map(|(address, _)| address)
    }

    fn blitter_step(&mut self, blitter: &Blitter) {
        self.early_irq |= blitter.blit_irq && blitter.is_busy;
    }
}

#[derive(Debug)]
struct Memory<O> {
    ram: TestChipRam,
    reads: usize,
    writes: usize,
    cck: usize,
    observer: O,
}

impl<O> Memory<O> {
    fn next_cck(&mut self) {
        self.cck += 1;
    }
}

impl<O: Observe> Memory<O> {
    fn record(&mut self, transfer: Transfer) {
        match transfer {
            Transfer::Read(_, _) => {
                self.reads += 1;
                self.observer.read(transfer, self.cck);
            }
            Transfer::Write(address, value) => {
                self.writes += 1;
                self.observer.write(address, value, self.cck);
            }
        }
    }

    fn read_chip_word(&mut self, address: u32) -> u16 {
        let value = self.ram.port().read_chip_word(address);
        self.record(Transfer::Read(address, value));
        value
    }
}

#[derive(Debug)]
pub struct Fixture {
    case: Case,
    initial_ram: TestChipRam,
    expected_ram: Vec<u8>,
    expected_moves: Vec<Move>,
    configured: Engine,
}

#[derive(Debug)]
pub struct Trial<O = ()> {
    engine: Engine,
    memory: Memory<O>,
    moves: Vec<Move>,
}

fn address(base: u32, index: usize, descends: bool) -> u32 {
    let index = if descends {
        BLIT_WORDS - 1 - index
    } else {
        index
    };
    base + 2 * index as u32
}

fn put(bytes: &mut [u8], address: u32, value: u16) {
    let offset = address as usize;
    bytes[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}

fn get(bytes: &[u8], address: u32) -> u16 {
    let offset = address as usize;
    u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
}

fn block_word(case: Case, index: usize) -> ([u16; 3], u16) {
    let row = index / WIDTH_WORDS % 2;
    let column = index % WIDTH_WORDS;
    let edges = EDGE_ROWS[row][column];
    let inclusive = INCLUSIVE_ROWS[row][column];
    let index = index as u16;
    let a = index.wrapping_mul(0x9e37).rotate_left(5) ^ 0xa53c;
    let b = index.wrapping_mul(0x4c79).rotate_left(1) ^ 0xf12a;
    let c = index.wrapping_mul(0x792d).rotate_right(3) ^ 0x3b21;
    match case {
        Case::Xor => ([a, 0, c], a ^ c),
        Case::MaskedCopy => ([a, b, c], (a & b) | (!a & c)),
        Case::InclusiveFill => ([edges, 0, 0], inclusive),
        Case::ExclusiveFill => ([edges, 0, 0], EXCLUSIVE_ROWS[row][column]),
        Case::XorFill => ([a, 0, a ^ edges], inclusive),
        Case::MaskedFill => {
            // Put edges in the selected input and distinct patterns in the
            // unselected bits of each image.
            (
                [a, (a & edges) | (!a & b), (!a & edges) | (a & c)],
                inclusive,
            )
        }
        _ => ([0; 3], HELD_WORD),
    }
}

fn block_fixture(case: Case, initial_ram: &mut TestChipRam) -> (Blitter, Vec<u8>) {
    let descends = case.descends();
    let mut blitter = Blitter::new();
    blitter.bltcon0 = match case {
        Case::Xor | Case::XorFill => 0x0b5a,
        Case::MaskedCopy | Case::MaskedFill => 0x0fca,
        Case::InclusiveFill | Case::ExclusiveFill => 0x09f0,
        _ => 0x01f0,
    };
    let fill = match case {
        Case::InclusiveFill | Case::XorFill | Case::MaskedFill => 0x0008,
        Case::ExclusiveFill => 0x0010,
        _ => 0,
    };
    blitter.bltcon1 = fill | (u16::from(descends) << 1);
    blitter.bltafwm = 0xffff;
    blitter.bltalwm = 0xffff;
    blitter.bltapt = address(SOURCE, 0, descends);
    blitter.bltdpt = address(DESTINATION, 0, descends);
    blitter.bltadat = HELD_WORD;
    let sources = case.block_sources();
    if sources.contains(&SOURCE_B) {
        blitter.bltbpt = address(SOURCE_B, 0, descends);
    } else if sources.contains(&SOURCE_C) {
        blitter.write_bltbdat(0x9b53);
    }
    if sources.contains(&SOURCE_C) {
        blitter.bltcpt = address(SOURCE_C, 0, descends);
    }
    blitter.set_dma_enabled(true);
    blitter.trigger_blit(((ROWS << 6) | WIDTH_WORDS) as u16);

    let mut expected_words = Vec::with_capacity(BLIT_WORDS);
    for index in 0..BLIT_WORDS {
        let (inputs, output) = block_word(case, index);
        for (base, value) in [SOURCE, SOURCE_B, SOURCE_C].into_iter().zip(inputs) {
            if sources.contains(&base) {
                put(initial_ram, address(base, index, descends), value);
            }
        }
        expected_words.push(output);
    }
    let mut expected_ram = initial_ram.to_vec();
    for (index, word) in expected_words.into_iter().enumerate() {
        put(
            &mut expected_ram,
            address(DESTINATION, index, descends),
            word,
        );
    }
    (blitter, expected_ram)
}

impl Fixture {
    pub fn new(case: Case) -> Self {
        let line = case.line();
        let ram_bytes = if line.is_some() {
            LINE_RAM_BYTES
        } else if case.block_sources().len() > 1 {
            MULTI_SOURCE_RAM_BYTES
        } else {
            RAM_BYTES
        };
        let mut initial_ram = TestChipRam::from(vec![SENTINEL; ram_bytes]);
        let mut expected_moves = Vec::new();
        let (configured, expected_ram) = if case == Case::CopperMoves {
            let mut copper = Copper::new();
            copper.cop1lc = LIST;
            copper.restart_list1();
            copper.set_dma_enabled(true);
            for index in 0..MOVE_COUNT {
                let pc = LIST + 4 * index as u32;
                let register = 0x180 + 2 * (index % 32) as u16;
                let value = (0x0513 + 0x01b7 * index) as u16 & 0x0fff;
                put(&mut initial_ram, pc, register);
                put(&mut initial_ram, pc + 2, value);
                expected_moves.push(Move {
                    fetches: 2 * (index + 1),
                    register,
                    value,
                });
            }
            (Engine::Copper(copper), initial_ram.to_vec())
        } else if let Some(line) = line {
            let (blitter, expected_ram) = line.configure(&mut initial_ram);
            (Engine::Blitter(blitter), expected_ram)
        } else {
            let (blitter, expected_ram) = block_fixture(case, &mut initial_ram);
            (Engine::Blitter(blitter), expected_ram)
        };
        Self {
            case,
            initial_ram,
            expected_ram,
            expected_moves,
            configured,
        }
    }

    fn with_observer<O>(&self, observer: O) -> Trial<O> {
        Trial {
            engine: self.configured.clone(),
            memory: Memory {
                ram: self.initial_ram.clone(),
                reads: 0,
                writes: 0,
                cck: 0,
                observer,
            },
            // Both a correct list and a spurious MOVE on every fetch fit.
            moves: Vec::with_capacity(2 * self.case.expected_work().moves),
        }
    }

    pub fn trial(&self) -> Trial {
        self.with_observer(())
    }

    pub fn replay(&self) -> Result<Work, String> {
        let mut trial = self.with_observer(Trace::default());
        let work = trial.run(self.case.expected_work());
        self.validate(&mut trial, work)?;
        let trace = &trial.memory.observer;
        let expected = self.expected_transfers();
        if trace.transfers != expected {
            let mismatch = trace
                .transfers
                .iter()
                .zip(&expected)
                .position(|(actual, expected)| actual != expected);
            return Err(format!(
                "transfer trace mismatch at {mismatch:?}: observed {} transfers, expected {}",
                trace.transfers.len(),
                expected.len()
            ));
        }
        if self.case.line().is_some() {
            if !trace
                .transfer_ccks
                .iter()
                .copied()
                .eq(Line::expected_transfer_ccks())
            {
                return Err(
                    "Blitter line grants did not alternate between read and write phases".into(),
                );
            }
            if trace.early_irq || trace.transfer_ccks.last() != Some(&(work.ccks - 1)) {
                return Err(
                    "Blitter line did not finish on the advance after its final write".into(),
                );
            }
        } else if self.case != Case::CopperMoves
            && (trace.transfer_ccks.last() != Some(&work.ccks) || trace.early_irq)
        {
            return Err("Blitter completion did not follow the final destination write".into());
        }
        Ok(work)
    }

    #[cfg(test)]
    #[allow(dead_code)] // Cargo sets cfg(test) for the standalone benchmark too.
    pub(super) fn replay_transfer_addresses(&self) -> Vec<u32> {
        let mut trial = self.with_observer(Trace::default());
        trial.run(self.case.expected_work());
        trial
            .memory
            .observer
            .transfers
            .into_iter()
            .map(|transfer| match transfer {
                Transfer::Read(address, _) | Transfer::Write(address, _) => address,
            })
            .collect()
    }

    fn expected_transfers(&self) -> Vec<Transfer> {
        if let Some(line) = self.case.line() {
            return line.expected_transfers(&self.initial_ram);
        }
        let mut transfers = Vec::new();
        let descends = self.case.descends();
        let destination = |index| {
            let pointer = address(DESTINATION, index, descends);
            Transfer::Write(pointer, get(&self.expected_ram, pointer))
        };
        match self.case {
            Case::CopperMoves => {
                for (index, instruction) in self.expected_moves.iter().enumerate() {
                    let pc = LIST + 4 * index as u32;
                    transfers.push(Transfer::Read(pc, instruction.register));
                    transfers.push(Transfer::Read(pc + 2, instruction.value));
                }
            }
            _ => {
                let sources = self.case.block_sources();
                // HRM chapter 6 describes the first two reads before the
                // first write when the source stream has one channel. With
                // more sources, the same order holds for each set of reads.
                for index in 0..BLIT_WORDS {
                    for &base in sources {
                        let pointer = address(base, index, descends);
                        transfers.push(Transfer::Read(pointer, get(&self.initial_ram, pointer)));
                    }
                    if index != 0 {
                        transfers.push(destination(index - 1));
                    }
                }
                transfers.push(destination(BLIT_WORDS - 1));
            }
        }
        transfers
    }

    fn validate<O>(&self, trial: &mut Trial<O>, observed: Work) -> Result<(), String> {
        let expected = self.case.expected_work();
        if observed != expected {
            return Err(format!(
                "work mismatch: observed {observed:?}, expected {expected:?}"
            ));
        }
        if trial.memory.ram[..] != self.expected_ram[..] {
            let offset = trial
                .memory
                .ram
                .iter()
                .zip(&self.expected_ram)
                .position(|(actual, expected)| actual != expected)
                .ok_or("RAM image lengths differ")?;
            return Err(format!(
                "RAM byte at {offset:#06x}: observed {:#04x}, expected {:#04x}",
                trial.memory.ram[offset], self.expected_ram[offset]
            ));
        }
        match &mut trial.engine {
            Engine::Blitter(blitter) => {
                if blitter.is_busy
                    || blitter.is_zero
                    || !blitter.poll_blit_irq()
                    || blitter.poll_blit_irq()
                {
                    return Err(
                        "Blitter did not finish with nonzero output and one completion interrupt"
                            .into(),
                    );
                }
                if let Some(line) = self.case.line() {
                    return line.validate_end(blitter);
                }
                let sources = self.case.block_sources();
                let descends = self.case.descends();
                let end_address = |base| {
                    if descends {
                        base - 2
                    } else {
                        base + 2 * BLIT_WORDS as u32
                    }
                };
                let source_end = |base, inactive| {
                    if sources.contains(&base) {
                        end_address(base)
                    } else {
                        inactive
                    }
                };
                let expected_pointers = (
                    source_end(SOURCE, SOURCE),
                    source_end(SOURCE_B, 0),
                    source_end(SOURCE_C, 0),
                    end_address(DESTINATION),
                );
                let pointers = (
                    blitter.bltapt,
                    blitter.bltbpt,
                    blitter.bltcpt,
                    blitter.bltdpt,
                );
                if pointers != expected_pointers || (blitter.cur_row, blitter.cur_col) != (ROWS, 0)
                {
                    return Err(format!(
                        "Blitter end state: pointers {pointers:04x?}, expected {expected_pointers:04x?}, row {}, column {}",
                        blitter.cur_row, blitter.cur_col
                    ));
                }
            }
            Engine::Copper(copper) => {
                if copper.cop_pc != LIST + 4 * MOVE_COUNT as u32
                    || copper.state != CopperState::FetchIR1
                {
                    return Err(format!(
                        "Copper end state: pointer {:#06x}, phase {:?}",
                        copper.cop_pc, copper.state
                    ));
                }
                if let Some(index) = trial
                    .moves
                    .iter()
                    .zip(&self.expected_moves)
                    .position(|(actual, expected)| actual != expected)
                {
                    return Err(format!(
                        "Copper MOVE {index}: observed {:?}, expected {:?}",
                        trial.moves[index], self.expected_moves[index]
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn validate_trial(&self, trial: &mut Trial, observed: Work) -> Result<(), String> {
        self.validate(trial, observed)
    }

    pub fn reset_trial(&self, trial: &mut Trial) {
        trial.engine.clone_from(&self.configured);
        trial.memory.ram.reset_from(&self.initial_ram);
        trial.memory.reads = 0;
        trial.memory.writes = 0;
        trial.memory.cck = 0;
        trial.moves.clear();
    }

    #[cfg(test)]
    #[allow(dead_code)] // Cargo sets cfg(test) for the standalone benchmark too.
    pub fn run_missing_last_write(&self) -> (Work, Result<(), String>) {
        let expected = self.case.expected_work();
        let drop_write_at = if let Some(line) = self.case.line() {
            (line.last_write(), expected.ccks - 1)
        } else {
            (
                address(DESTINATION, BLIT_WORDS - 1, self.case.descends()),
                expected.ccks,
            )
        };
        let mut trial = self.with_observer(Trace {
            drop_write_at: Some(drop_write_at),
            ..Trace::default()
        });
        let work = trial.run(expected);
        (work, self.validate(&mut trial, work))
    }
}

impl Trial {
    pub fn run_batch(&mut self, expected: Work) -> Work {
        self.run(expected)
    }
}

impl<O> Trial<O> {
    fn run(&mut self, expected: Work) -> Work
    where
        O: Observe,
    {
        let memory = &mut self.memory;
        let (ccks, units) = match &mut self.engine {
            Engine::Blitter(blitter) => {
                let starting_pixels = blitter.line_pixels_left;
                // One excess CCK distinguishes a late or stuck operation.
                for _ in 0..=expected.ccks {
                    memory.next_cck();
                    let mut transfer = None;
                    let suppress_write = memory.observer.suppressed_write(memory.cck);
                    blitter.step_cck(
                        &mut memory.ram.port().observe(&mut transfer, suppress_write),
                        true,
                    );
                    if let Some(transfer) = transfer {
                        memory.record(transfer);
                    }
                    memory.observer.blitter_step(blitter);
                    if !blitter.is_busy {
                        break;
                    }
                }
                let units = if starting_pixels == 0 {
                    memory.writes
                } else {
                    starting_pixels.saturating_sub(blitter.line_pixels_left)
                };
                (memory.cck, units)
            }
            Engine::Copper(copper) => {
                // Each iteration supplies an available fetch slot. The list
                // contains no beam-dependent instructions and excludes WAIT.
                for fetches in 1..=expected.reads {
                    if !copper.is_active_fetching() {
                        break;
                    }
                    memory.next_cck();
                    let word = memory.read_chip_word(copper.cop_pc);
                    if let Some((register, value)) = copper.receive_dma_word(word, 2, 20, false) {
                        self.moves.push(Move {
                            fetches,
                            register,
                            value,
                        });
                    }
                }
                (0, self.moves.len())
            }
        };
        Work {
            units,
            ccks,
            reads: memory.reads,
            writes: memory.writes,
            moves: self.moves.len(),
        }
    }
}

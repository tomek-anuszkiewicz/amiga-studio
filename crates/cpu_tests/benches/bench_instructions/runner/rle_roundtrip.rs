//! Validated block compression and decompression for the component performance benchmark.

use super::super::component_benchmark_trace::{self, Request};
use super::{
    assemble_program, assembler, execute_on_bus, mapped_memory, measure_series, repository_root,
    run_program, sha256, AssembledProgram, Assembler, ExecutionCounts, Fixture, ProgramBus,
    ProgramIdentity, ProgramMeasurement, SeriesTiming, END_MARKER, FAST_RAM_BASE,
};
use cpu::Cpu;
use memory_bus::{A500Config, A500Preset, MemoryState, VideoStandard};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::ops::Range;
use std::path::Path;

#[cfg(test)]
#[allow(
    dead_code,
    unused_imports,
    reason = "Cargo also sets cfg(test) for this benchmark executable without a test harness"
)]
#[path = "../../../tests/benchmark_roundtrip/cases.rs"]
mod cases;

pub const ROUND_TRIP_CASE_ID: &str = "cpu/rle_roundtrip";
const FIXTURE_DIRECTORY: &str = "benchmarks/cpu_workloads/rle_roundtrip";
const PROTOCOL: &str = "cpu-rle-roundtrip-v1";
const MACHINE_SETUP: &str = "expanded_power_user_pal_physical_memory";
const INITIAL_SR: u16 = 0x2700;
const SOURCE_START: u32 = FAST_RAM_BASE + 0x1000;
const PACKET_START: u32 = FAST_RAM_BASE + 0x1400;
const RESTORED_START: u32 = FAST_RAM_BASE + 0x1800;
const STACK_TOP: u32 = FAST_RAM_BASE + 0x2100;
// At most two return addresses are active, one for each nested call.
const STACK_BYTES: u32 = 8;
const PACKET_CAPACITY: u32 = 512;
const GUARD_BYTES: u32 = 16;
const GUARD: u8 = 0xA5;
const INSTRUCTION_LIMIT: usize = 10_000;
// Fixed observations of this fixture on the cycle-stepped CPU model.
const EXPECTED_COUNTS: ExecutionCounts = ExecutionCounts {
    clocks: 68_464,
    targets: 0,
    total: 8_701,
};

pub enum RoundTripError {
    Setup(String),
    GuestWork(String),
}

impl From<String> for RoundTripError {
    fn from(error: String) -> Self {
        Self::Setup(error)
    }
}

struct RoundTrip {
    source: Vec<u8>,
    packets: Vec<u8>,
    checksum: u16,
}

impl RoundTrip {
    // The test data is a spelled-out packet stream. Expand each declared row to
    // derive the source independently of the guest's packet selection.
    fn from_packets(text: &str) -> Result<Self, String> {
        let mut source = Vec::new();
        let mut packets = Vec::new();
        for row in text.lines() {
            let packet: Vec<u8> = row
                .split('#')
                .next()
                .unwrap_or_default()
                .split_ascii_whitespace()
                .map(|byte| {
                    u8::from_str_radix(byte, 16)
                        .map_err(|_| format!("invalid fixture packet byte {byte}"))
                })
                .collect::<Result<_, _>>()?;
            let Some((&header, payload)) = packet.split_first() else {
                continue;
            };
            let length = usize::from(header & 0x7F) + 1;
            if header & 0x80 != 0 && payload.len() == 1 {
                source.extend(std::iter::repeat_n(payload[0], length));
            } else if header & 0x80 == 0 && payload.len() == length {
                source.extend_from_slice(payload);
            } else {
                return Err("fixture packet payload does not match its header".to_owned());
            }
            packets.extend_from_slice(&packet);
        }
        let limit = (PACKET_START - SOURCE_START - 2 * GUARD_BYTES) as usize;
        if source.is_empty() || source.len() > limit || packets.len() > PACKET_CAPACITY as usize {
            return Err("fixture data does not fit the workload memory layout".to_owned());
        }
        let (first, second) = source.iter().fold((0u16, 0u16), |(first, second), &byte| {
            let first = (first + u16::from(byte)) % 255;
            (first, (second + first) % 255)
        });
        let checksum = (second << 8) | first;
        Ok(Self {
            source,
            packets,
            checksum,
        })
    }

    fn source_end(&self) -> u32 {
        SOURCE_START + self.source.len() as u32
    }

    fn packet_end(&self) -> u32 {
        PACKET_START + self.packets.len() as u32
    }

    fn restored_end(&self) -> u32 {
        RESTORED_START + self.source.len() as u32
    }

    fn guard_ranges(&self) -> [(&'static str, Range<u32>); 8] {
        let packet_limit = PACKET_START + PACKET_CAPACITY;
        [
            ("source prefix", SOURCE_START - GUARD_BYTES..SOURCE_START),
            (
                "source suffix",
                self.source_end()..self.source_end() + GUARD_BYTES,
            ),
            ("packet prefix", PACKET_START - GUARD_BYTES..PACKET_START),
            (
                "packet suffix",
                self.packet_end()..packet_limit + GUARD_BYTES,
            ),
            (
                "restored prefix",
                RESTORED_START - GUARD_BYTES..RESTORED_START,
            ),
            (
                "restored suffix",
                self.restored_end()..self.restored_end() + GUARD_BYTES,
            ),
            (
                "stack prefix",
                STACK_TOP - STACK_BYTES - GUARD_BYTES..STACK_TOP - STACK_BYTES,
            ),
            ("stack suffix", STACK_TOP..STACK_TOP + GUARD_BYTES),
        ]
    }

    fn initialize(&self, image: Vec<u8>, entry: u32, program_end: u32) -> Result<Fixture, String> {
        let config = A500Config::from_preset(A500Preset::ExpandedPowerUser, VideoStandard::Pal);
        let mut bus = mapped_memory(&config, FAST_RAM_BASE, &image)?;
        for (_, addresses) in self.guard_ranges() {
            for address in addresses {
                bus.write_byte_debug(address, GUARD);
            }
        }
        for (start, bytes, mask) in [
            (SOURCE_START, self.source.as_slice(), 0),
            (PACKET_START, self.packets.as_slice(), 0xFF),
            (RESTORED_START, self.source.as_slice(), 0xFF),
        ] {
            for (offset, byte) in bytes.iter().enumerate() {
                bus.write_byte_debug(start + offset as u32, byte ^ mask);
            }
        }

        let mut cpu = Cpu::new();
        cpu.state.set_sr(INITIAL_SR);
        cpu.state.set_ssp(STACK_TOP);
        cpu.state.set_a_long(0, SOURCE_START);
        cpu.state.set_a_long(1, PACKET_START);
        cpu.state.set_a_long(2, RESTORED_START);
        cpu.state.set_a_long(3, self.source_end());
        cpu.state.set_a_long(4, PACKET_START);
        cpu.set_pc_and_prime_prefetch(entry, &mut bus.cpu_bus());
        Ok(Fixture {
            initial_cpu: cpu,
            initial_bus: super::ProgramBus::Memory(bus),
            image,
            origin: FAST_RAM_BASE,
            program_end,
            executable_regions: Vec::new(),
            instruction_limit: INSTRUCTION_LIMIT,
            target_count: 0,
            wake_ipl: None,
        })
    }

    fn validate(
        &self,
        fixture: &Fixture,
        cpu: &Cpu,
        bus: &MemoryState,
        counts: ExecutionCounts,
    ) -> Result<(), String> {
        self.validate_memory(fixture, cpu, |address| bus.read_byte_debug(address), counts)
    }

    fn validate_program(
        &self,
        fixture: &Fixture,
        cpu: &Cpu,
        bus: &ProgramBus,
        counts: ExecutionCounts,
    ) -> Result<(), String> {
        match bus {
            ProgramBus::Memory(memory) => self.validate(fixture, cpu, memory, counts),
            ProgramBus::Board(board) => self.validate_memory(
                fixture,
                cpu,
                |address| board.read_storage_byte_debug(address),
                counts,
            ),
        }
    }

    fn validate_memory(
        &self,
        fixture: &Fixture,
        cpu: &Cpu,
        read_byte: impl Fn(u32) -> u8,
        counts: ExecutionCounts,
    ) -> Result<(), String> {
        let state = &cpu.state;
        if state.instruction_pc() != fixture.program_end || state.is_stopped() || state.is_halted()
        {
            return Err("CPU did not finish at the end marker in its running state".to_owned());
        }
        check_bytes(&read_byte, fixture.program_end, END_MARKER, "end marker")?;
        check_bytes(&read_byte, SOURCE_START, &self.source, "source block")?;
        check_bytes(
            &read_byte,
            PACKET_START,
            &self.packets,
            "compressed packets",
        )?;
        check_bytes(&read_byte, RESTORED_START, &self.source, "restored block")?;
        for (name, mut addresses) in self.guard_ranges() {
            if let Some(address) = addresses.find(|&address| read_byte(address) != GUARD) {
                return Err(format!("{name} guard changed at ${address:06X}"));
            }
        }
        for (register, value) in [
            (0, self.packet_end()),
            (1, self.restored_end()),
            (2, RESTORED_START),
            (3, self.source_end()),
            (4, PACKET_START),
            (5, self.packet_end()),
            (6, self.restored_end()),
            (7, STACK_TOP),
        ] {
            if state.a_long(register) != value {
                return Err(format!("CPU ended with the wrong A{register}"));
            }
        }
        if state.d_long(0) != self.source.len() as u32
            || state.d_long(1) != self.packets.len() as u32
        {
            return Err("guest returned the wrong source or packet length".to_owned());
        }
        if state.d_long(2) != u32::from(self.checksum) {
            return Err("guest returned the wrong restored block checksum".to_owned());
        }
        if state.sr() != INITIAL_SR || state.ipl() != 0 || state.usp() != 0 {
            return Err("CPU ended with the wrong status or inactive stack pointer".to_owned());
        }
        if counts != EXPECTED_COUNTS {
            return Err(format!("expected {EXPECTED_COUNTS:?}, executed {counts:?}"));
        }
        Ok(())
    }
}

fn check_bytes(
    read_byte: impl Fn(u32) -> u8,
    start: u32,
    bytes: &[u8],
    name: &str,
) -> Result<(), String> {
    for (offset, &expected) in bytes.iter().enumerate() {
        let actual = read_byte(start + offset as u32);
        if actual != expected {
            return Err(format!(
                "{name} differs at offset {offset}: expected {expected:02X}, found {actual:02X}"
            ));
        }
    }
    Ok(())
}

#[derive(Default, Serialize)]
struct BranchOutcomes {
    taken_forward: usize,
    taken_backward: usize,
    not_taken: usize,
}

#[derive(Default, Serialize)]
struct ExecutionProfile {
    instruction_addresses: BTreeSet<u32>,
    primary_opcodes: BTreeSet<String>,
    instruction_encodings: BTreeSet<Vec<u16>>,
    mnemonic_counts: BTreeMap<&'static str, usize>,
    branch_outcomes: BTreeMap<&'static str, BranchOutcomes>,
}

fn execution_profile(fixture: &Fixture, workload: &RoundTrip) -> Result<ExecutionProfile, String> {
    let mut profile = ExecutionProfile::default();
    let mut cpu = fixture.initial_cpu.clone();
    let mut bus = fixture.initial_bus.memory_snapshot();
    let counts = execute_on_bus(fixture, &mut cpu, &mut bus.cpu_bus(), |pc, next_pc, bus| {
        let (instruction, length) =
            disassembler::disassemble(pc, |addr| bus.read_word_untimed(addr));
        let words = &instruction.words[..instruction.word_count];
        let opcode = words[0];
        let mnemonic = instruction.mnemonic;
        profile.instruction_addresses.insert(pc);
        profile.primary_opcodes.insert(format!("{opcode:04X}"));
        profile.instruction_encodings.insert(words.to_vec());
        *profile.mnemonic_counts.entry(mnemonic).or_default() += 1;
        // Bcc (including BRA and BSR) and DBcc are relative branches.
        if opcode & 0xF000 == 0x6000 || opcode & 0xF0F8 == 0x50C8 {
            let outcomes = profile.branch_outcomes.entry(mnemonic).or_default();
            if pc + length == next_pc {
                outcomes.not_taken += 1;
            } else if next_pc < pc {
                outcomes.taken_backward += 1;
            } else {
                outcomes.taken_forward += 1;
            }
        }
    })?;
    workload.validate(fixture, &cpu, &bus, counts)?;
    Ok(profile)
}

#[derive(Deserialize, Serialize)]
struct FixtureIdentity {
    #[serde(flatten)]
    program: ProgramIdentity,
    machine_setup: String,
    assembler_release: String,
    input_sha256: String,
    packets_sha256: String,
    input_bytes: usize,
    compressed_bytes: usize,
    restored_fletcher16: u16,
    source_start: u32,
    packet_start: u32,
    packet_capacity: u32,
    restored_start: u32,
    stack_top: u32,
    guard_bytes: u32,
    guard_value: u8,
    initial_sr: u16,
    instruction_limit: usize,
}

#[derive(Serialize)]
struct RoundTripResult {
    units_per_run: usize,
    instructions_per_run: usize,
    clocks_per_run: u64,
    samples: Vec<SeriesTiming>,
}

#[derive(Serialize)]
struct RoundTripReport {
    schema_version: u32,
    protocol: &'static str,
    case_id: &'static str,
    unit: &'static str,
    duration_ms: u64,
    series: usize,
    fixture: FixtureIdentity,
    result: RoundTripResult,
    execution_profile: ExecutionProfile,
}

fn prepare_roundtrip(
    root: &Path,
    output: &Path,
    assembler: &Assembler,
) -> Result<(RoundTrip, Fixture, FixtureIdentity), String> {
    let directory = root.join(FIXTURE_DIRECTORY);
    let source =
        fs::read_to_string(directory.join("program.s")).map_err(|error| error.to_string())?;
    let packets =
        fs::read_to_string(directory.join("packets.hex")).map_err(|error| error.to_string())?;
    let workload = RoundTrip::from_packets(&packets)?;
    let AssembledProgram {
        identity, image, ..
    } = assemble_program(
        assembler,
        output,
        FAST_RAM_BASE,
        (SOURCE_START - GUARD_BYTES - FAST_RAM_BASE) as usize,
        &source,
        &source,
    )?;
    identify_roundtrip(workload, image, identity, assembler.release.clone())
}

fn identify_roundtrip(
    workload: RoundTrip,
    image: Vec<u8>,
    identity: ProgramIdentity,
    assembler_release: String,
) -> Result<(RoundTrip, Fixture, FixtureIdentity), String> {
    let fixture = workload.initialize(image, identity.entry, identity.program_end)?;
    let identity = FixtureIdentity {
        program: identity,
        machine_setup: MACHINE_SETUP.to_owned(),
        assembler_release,
        input_sha256: sha256(&workload.source),
        packets_sha256: sha256(&workload.packets),
        input_bytes: workload.source.len(),
        compressed_bytes: workload.packets.len(),
        restored_fletcher16: workload.checksum,
        source_start: SOURCE_START,
        packet_start: PACKET_START,
        packet_capacity: PACKET_CAPACITY,
        restored_start: RESTORED_START,
        stack_top: STACK_TOP,
        guard_bytes: GUARD_BYTES,
        guard_value: GUARD,
        initial_sr: INITIAL_SR,
        instruction_limit: INSTRUCTION_LIMIT,
    };
    Ok((workload, fixture, identity))
}

fn pinned_assembler(root: &Path) -> Result<Assembler, String> {
    assembler(root).map_err(|_| {
        "pinned assembler unavailable or failed validation. Run ./tools/bootstrap/bootstrap.ps1 -Assembler"
            .to_owned()
    })
}

#[derive(Deserialize, Serialize)]
struct PeakWorkload {
    case_id: String,
    unit: String,
    expected_per_batch: PeakCounts,
    fixture: FixtureIdentity,
    assembler_sha256: String,
}

#[derive(Deserialize, Serialize)]
struct PeakCounts {
    units: u64,
    instructions: usize,
    clocks: u64,
}

pub fn peak_roundtrip(request: &Request) -> Result<(), RoundTripError> {
    let root = repository_root()?;
    let (workload, fixture, identity, assembler_sha256) = if request.measure {
        let prepared: PeakWorkload = serde_json::from_slice(
            &fs::read(request.directory.join("workload.json"))
                .map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let image =
            fs::read(request.directory.join("program.bin")).map_err(|error| error.to_string())?;
        let directory = root.join(FIXTURE_DIRECTORY);
        let source = fs::read(directory.join("program.s")).map_err(|error| error.to_string())?;
        if prepared.fixture.program.image_sha256 != sha256(&image)
            || prepared.fixture.program.source_sha256 != sha256(&source)
        {
            return Err("prepared CPU workload source or guest image changed"
                .to_owned()
                .into());
        }
        let packets =
            fs::read_to_string(directory.join("packets.hex")).map_err(|error| error.to_string())?;
        let (workload, fixture, identity) = identify_roundtrip(
            RoundTrip::from_packets(&packets)?,
            image,
            prepared.fixture.program,
            prepared.fixture.assembler_release,
        )?;
        (workload, fixture, identity, prepared.assembler_sha256)
    } else {
        let assembler = pinned_assembler(&root)?;
        let (workload, fixture, identity) =
            prepare_roundtrip(&root, &request.directory, &assembler)?;
        let mut cpu = fixture.initial_cpu.clone();
        let mut bus = fixture.initial_bus.memory_snapshot();
        let counts = execute_on_bus(&fixture, &mut cpu, &mut bus.cpu_bus(), |_, _, _| {})
            .map_err(RoundTripError::GuestWork)?;
        workload
            .validate(&fixture, &cpu, &bus, counts)
            .map_err(RoundTripError::GuestWork)?;
        (workload, fixture, identity, assembler.sha256)
    };
    if request.measure {
        let mut measurement = ProgramMeasurement::new(&fixture);
        component_benchmark_trace::measure(&request.directory, || {
            let (elapsed, counts) = run_program(
                &fixture,
                Some(EXPECTED_COUNTS),
                &mut measurement.cpu,
                &mut measurement.bus,
            )?;
            workload.validate_program(&fixture, &measurement.cpu, &measurement.bus, counts)?;
            Ok((elapsed, 1))
        })
        .map_err(RoundTripError::GuestWork)?;
    }
    let report = PeakWorkload {
        case_id: ROUND_TRIP_CASE_ID.to_owned(),
        unit: "block round trip".to_owned(),
        expected_per_batch: PeakCounts {
            units: 1,
            instructions: EXPECTED_COUNTS.total,
            clocks: EXPECTED_COUNTS.clocks,
        },
        fixture: identity,
        assembler_sha256,
    };
    let json = serde_json::to_string(&report).map_err(|error| error.to_string())?;
    request.write_workload(&json)?;
    Ok(())
}

pub fn measure_roundtrip(
    duration_ms: u64,
    series: usize,
    report_path: &Path,
) -> Result<(), RoundTripError> {
    let root = repository_root()?;
    let output = root
        .join(".agent/tmp/benchmarks/cpu_roundtrip")
        .join(std::process::id().to_string())
        .join(ROUND_TRIP_CASE_ID);
    fs::create_dir_all(&output).map_err(|error| error.to_string())?;
    let assembler = pinned_assembler(&root)?;
    let (workload, fixture, identity) = prepare_roundtrip(&root, &output, &assembler)?;
    let mut measurement = ProgramMeasurement::new(&fixture);
    let target_ns = u128::from(duration_ms) * 1_000_000;
    let mut samples = Vec::with_capacity(series);
    for _ in 0..series {
        samples.push(
            measure_series(&fixture, &mut measurement, target_ns, |cpu, bus, counts| {
                workload.validate_program(&fixture, cpu, bus, counts)
            })
            .map_err(RoundTripError::GuestWork)?,
        );
    }
    let counts = measurement
        .counts
        .ok_or_else(|| "measured program has no counts".to_owned())?;
    let report = RoundTripReport {
        schema_version: 2,
        protocol: PROTOCOL,
        case_id: ROUND_TRIP_CASE_ID,
        unit: "block round trip",
        duration_ms,
        series,
        fixture: identity,
        result: RoundTripResult {
            units_per_run: 1,
            instructions_per_run: counts.total,
            clocks_per_run: counts.clocks,
            samples,
        },
        execution_profile: execution_profile(&fixture, &workload)
            .map_err(RoundTripError::GuestWork)?,
    };
    let json = serde_json::to_vec_pretty(&report).map_err(|error| error.to_string())?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(report_path)
        .and_then(|mut file| file.write_all(&json))
        .map_err(|error| error.to_string())?;
    Ok(())
}

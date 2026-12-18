//! Windowless floppy workloads shared by native and Wasm benchmarks.

#[path = "../../runners/direct_load.rs"]
mod direct_load;
#[path = "sample.rs"]
mod sample;

use floppy_image::{
    prepare_tracks, DiskImageFormat, PreparedTrack, RecordedTrack, SECTORS_PER_TRACK,
    SECTOR_DATA_BYTES,
};
use machine_loop::config::{mask::dmacon::BIT_DSKEN, A500Config, VideoStandard};
use machine_loop::floppy::{FloppyDisk, Track};
use machine_loop::A500Machine;
use sample::{observe_guest, Observation, Sampler, READ_MARKER, WRITE_MARKER};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::Duration;

const READ_ADF: &[u8] = include_bytes!("../fixtures/read.adf");
const WRITE_ADF: &[u8] = include_bytes!("../fixtures/write.adf");
const SCRATCH_SECTOR: usize = 21;
const PAL: VideoStandard = VideoStandard::Pal;
const SETUP_TIMEOUT: Duration = Duration::from_secs(12);
const SAMPLE_TIMEOUT: Duration = Duration::from_secs(25);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Workload {
    Read,
    Write,
    InsertedStopped,
    InsertedSpinning,
    EjectedSpinning,
}

impl Workload {
    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "read" => Ok(Self::Read),
            "write" => Ok(Self::Write),
            "inserted_stopped" => Ok(Self::InsertedStopped),
            "inserted_spinning" => Ok(Self::InsertedSpinning),
            "ejected_spinning" => Ok(Self::EjectedSpinning),
            _ => Err(format!("Unknown windowless floppy workload {name}")),
        }
    }

    fn program(self) -> &'static [u8] {
        match self {
            Self::Read => include_bytes!("../fixtures/read.bin"),
            Self::Write => include_bytes!("../fixtures/write.bin"),
            Self::InsertedStopped => include_bytes!("../fixtures/inserted_stopped.bin"),
            Self::InsertedSpinning => include_bytes!("../fixtures/inserted_spinning.bin"),
            Self::EjectedSpinning => include_bytes!("../fixtures/ejected_spinning.bin"),
        }
    }

    fn marker(self) -> u16 {
        match self {
            Self::Read => READ_MARKER,
            Self::Write => WRITE_MARKER,
            Self::InsertedStopped => 0x4654,
            Self::InsertedSpinning => 0x4655,
            Self::EjectedSpinning => 0x4656,
        }
    }

    fn transfer(self) -> bool {
        matches!(self, Self::Read | Self::Write)
    }

    fn adf(self) -> &'static [u8] {
        if self == Self::Write {
            WRITE_ADF
        } else {
            READ_ADF
        }
    }
}

fn prepare(work: Workload) -> Result<A500Machine, String> {
    let mut machine = A500Machine::new(A500Config::standard_1mb(PAL));
    {
        let tracks = prepare_tracks(work.adf(), PAL)?
            .into_iter()
            .map(|track| match track {
                PreparedTrack::Empty => Ok(Track::silent()),
                PreparedTrack::Sector { packed_bits } => {
                    Track::from_grid_cells(PAL.color_clock_hz(), packed_bits)
                }
                PreparedTrack::Raw {
                    bit_count,
                    packed_bits,
                } => Track::from_packed_revolution(bit_count, packed_bits),
            })
            .collect::<Result<_, _>>()?;
        let disk = FloppyDisk::from_tracks(tracks)?;
        let mut drive = machine.floppy.drive_mut(0);
        drive.insert_disk(disk);
        drive.write_protected = work != Workload::Write;
    }
    if work == Workload::Write {
        machine.floppy.enable_floppy_recording_observer();
    }
    direct_load::load(&mut machine, work.program());
    Ok(machine)
}

fn field(
    machine: &mut A500Machine,
    mut writes: Option<&mut WriteObservations>,
) -> Result<(), String> {
    let field_number = machine.memory_bus.denise.frame_builder.frame_number;
    loop {
        machine.step_line();
        if let Some(writes) = writes.as_deref_mut() {
            writes.observe_gate(machine);
        }
        while let Some(sample) = machine.memory_bus.paula.audio.pop_sample() {
            std::hint::black_box(sample);
        }
        if machine.cpu.state.is_halted() {
            return Err("The floppy guest CPU halted".into());
        }
        if machine.memory_bus.denise.frame_builder.frame_number != field_number {
            return Ok(());
        }
    }
}

fn observe(machine: &A500Machine) -> Observation {
    let drive = machine.floppy.drive(0);
    Observation {
        field: machine.memory_bus.denise.frame_builder.frame_number,
        guest: observe_guest(|address| machine.memory_bus.memory.read_chip_word_debug(address)),
        ready: drive.selected && drive.is_ready(),
    }
}

fn static_title(machine: &A500Machine) -> Result<(), String> {
    let pixels = machine.memory_bus.denise.frame_builder.frame_buffer();
    let title_colors = [0xff111122, 0xffcceeff, 0xff113355];
    if machine.memory_bus.agnus.dma.planecount() != 4
        || !title_colors.iter().all(|color| pixels.contains(color))
    {
        return Err("The floppy title is absent from the completed four-plane PAL field".into());
    }
    Ok(())
}

#[derive(Debug, Serialize)]
struct DriveState {
    inserted: bool,
    ready: bool,
    motor_on: bool,
    angle_start: [u64; 2],
    angle_end: [u64; 2],
    index_high: bool,
    data_high: bool,
    disk_dma_disabled: bool,
}

fn angle(machine: &A500Machine) -> Result<[u64; 2], String> {
    let state = serde_json::to_value(machine.floppy.drive(0).with_tracks(()))
        .map_err(|error| error.to_string())?;
    let read = |key| {
        state[key]
            .as_u64()
            .ok_or("Saved drive angle is unavailable")
    };
    Ok([read("rotation_bit")?, read("cell_phase")?])
}

fn check_dma_off(machine: &A500Machine) -> Result<(), String> {
    if machine.memory_bus.agnus.dma.dmacon & BIT_DSKEN != 0
        || machine.memory_bus.paula.dma_enables & BIT_DSKEN != 0
        || machine.memory_bus.paula.dma_active
        || machine.memory_bus.paula.dma_armed
    {
        return Err("Disk DMA was enabled in an idle drive case".into());
    }
    Ok(())
}

fn signals(machine: &A500Machine) -> (bool, bool, bool) {
    let pins = &machine.floppy.pins;
    (
        machine.floppy.drive(0).is_ready(),
        pins.index_high,
        pins.read_data_high,
    )
}

fn drive_boundary(machine: &mut A500Machine, work: Workload) -> Result<DriveState, String> {
    check_dma_off(machine)?;
    let drive = machine.floppy.drive(0);
    let inserted = drive.disk_inserted;
    let motor_on = drive.motor_on;
    let angle_start = angle(machine)?;
    let (ready, mut index_high, mut data_high) = signals(machine);
    let ejected = work == Workload::EjectedSpinning;
    let stopped = work == Workload::InsertedStopped;
    if !drive.selected
        || inserted == ejected
        || motor_on == stopped
        || ready != (!stopped && !ejected)
    {
        return Err("DF0 did not reach the requested inserted, READY and motor state".into());
    }
    let one_millisecond = PAL.color_clock_hz().div_ceil(1000);
    for _ in 0..one_millisecond {
        machine.step_cck();
        check_dma_off(machine)?;
        let (ready_now, index_now, data_now) = signals(machine);
        if ready_now != ready {
            return Err("DF0 READY changed during the one-millisecond state check".into());
        }
        index_high &= index_now;
        data_high &= data_now;
    }
    let angle_end = angle(machine)?;
    if (angle_start == angle_end) != stopped || (ejected && (!index_high || !data_high)) {
        return Err("DF0 angle or its INDEX and READ DATA levels do not match the case".into());
    }
    Ok(DriveState {
        inserted,
        ready,
        motor_on,
        angle_start,
        angle_end,
        index_high,
        data_high,
        disk_dma_disabled: true,
    })
}

struct RecordedSurface {
    surface: usize,
    packed_bits: Vec<u8>,
    exceptional_positions: Vec<u32>,
}

struct WriteObservations {
    gate_high: bool,
    completed_gates: usize,
    surfaces: Vec<RecordedSurface>,
}

impl WriteObservations {
    fn new(machine: &A500Machine) -> Self {
        Self {
            gate_high: machine.floppy.pins.write_enable_high,
            completed_gates: 0,
            surfaces: Vec::new(),
        }
    }

    fn observe_gate(&mut self, machine: &A500Machine) {
        // The guest writes 546 words at seven CCKs per cell, then waits for
        // INDEX and two timer intervals. Both gate states outlast a line.
        let high = machine.floppy.pins.write_enable_high;
        self.completed_gates += usize::from(high && !self.gate_high);
        self.gate_high = high;
    }

    fn collect(&mut self, machine: &mut A500Machine) -> Result<(), String> {
        let mut valid = true;
        machine.floppy.collect_changed_tracks(|change| {
            let mut snapshot = RecordedSurface {
                surface: change.surface,
                packed_bits: Vec::new(),
                exceptional_positions: Vec::new(),
            };
            valid &= change
                .track
                .copy_recording_cells(
                    &mut snapshot.packed_bits,
                    &mut snapshot.exceptional_positions,
                )
                .is_some();
            self.surfaces.push(snapshot);
        });
        if !valid {
            return Err("No packed recording".into());
        }
        Ok(())
    }
}

fn write_is_idle(machine: &A500Machine) -> bool {
    observe(machine).guest.write_idle
        && machine.floppy.pins.write_enable_high
        && !machine.memory_bus.paula.pins.disk_write_enable
}

fn verify_write(
    machine: &mut A500Machine,
    mut writes: WriteObservations,
    report: &mut Value,
    now: &impl Fn() -> Result<Duration, String>,
) -> Result<(), String> {
    let deadline = now()? + WRITE_TIMEOUT;
    while !write_is_idle(machine) {
        if now()? >= deadline {
            return Err("Timed out waiting for the floppy write gate to close".into());
        }
        machine.step_line();
        writes.observe_gate(machine);
        writes.collect(machine)?;
    }
    writes.collect(machine)?;
    let mut adf = WRITE_ADF.to_vec();
    let format = DiskImageFormat::from_bytes(&adf)?;
    let mut interpreted = 0;
    let completed = writes.completed_gates;
    const TRACK_BYTES: usize = SECTORS_PER_TRACK * SECTOR_DATA_BYTES;
    for snapshot in writes.surfaces {
        let surface = snapshot.surface;
        let start = surface * TRACK_BYTES;
        let surface_bytes = start..start + TRACK_BYTES;
        let original: [u8; TRACK_BYTES] = adf
            .get(surface_bytes.clone())
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or("Recorded surface lies outside the benchmark ADF")?;
        format.apply_recorded_track(
            &mut adf,
            surface,
            RecordedTrack {
                standard: PAL,
                packed_bits: &snapshot.packed_bits,
                exceptional_positions: &snapshot.exceptional_positions,
            },
        )?;
        interpreted += adf[surface_bytes]
            .chunks_exact(SECTOR_DATA_BYTES)
            .zip(original.chunks_exact(SECTOR_DATA_BYTES))
            .filter(|(result, before)| result != before)
            .count();
    }
    report["writeback"] = json!({
        "completed_gates": completed, "interpreted_sectors": interpreted, "first_observed_gate": Value::Null,
    });
    let offset = SCRATCH_SECTOR * SECTOR_DATA_BYTES;
    let scratch_end = offset + SECTOR_DATA_BYTES;
    let expected: [u8; SECTOR_DATA_BYTES] = std::array::from_fn(|index| (index as u8) ^ 0xa5);
    let guest = observe(machine).guest;
    if guest.marker != WRITE_MARKER || guest.fault != 0 {
        return Err("The floppy write guest stopped before the write gate closed".into());
    }
    let transfers = usize::from(guest.transfers);
    if completed == 0 || completed != transfers {
        return Err(format!(
            "Closed write gate count {completed} differs from guest DMA completions {transfers}"
        ));
    }
    if WRITE_ADF.get(offset..scratch_end) == Some(expected.as_slice()) {
        return Err("The pristine floppy image already contains the expected scratch bytes".into());
    }
    if adf.get(offset..scratch_end) != Some(expected.as_slice()) {
        return Err("Completed recordings did not publish all 512 expected scratch bytes".into());
    }
    if adf.len() != WRITE_ADF.len()
        || adf[..offset] != WRITE_ADF[..offset]
        || adf[scratch_end..] != WRITE_ADF[scratch_end..]
    {
        return Err("A recording changed bytes outside the floppy scratch sector".into());
    }
    let digest = |bytes: &[u8]| {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    report["writeback"]["guest_transfers"] = json!(transfers);
    report["writeback"]["output_adf"] = json!({
        "bytes": adf.len(),
        "prefix_sha256": digest(&adf[..offset]),
        "scratch_sha256": digest(&adf[offset..scratch_end]),
        "suffix_sha256": digest(&adf[scratch_end..]),
    });
    report["writeback"]["scratch_matches"] = json!(true);
    Ok(())
}

fn run(
    machine: &mut A500Machine,
    work: Workload,
    report: &mut Value,
    now: &impl Fn() -> Result<Duration, String>,
    peak: bool,
) -> Result<(), String> {
    let sampler = Sampler::new(work.transfer().then_some(work.marker()));
    let mut sampler = if peak { sampler.with_peak() } else { sampler };
    let mut writes = (work == Workload::Write).then(|| WriteObservations::new(machine));
    let mut setup_complete = false;
    let mut sample_started = None;
    let setup_deadline = now()? + SETUP_TIMEOUT;
    loop {
        field(machine, writes.as_mut())?;
        let boundary_at = if peak { Some(now()?) } else { None };
        let mut point = observe(machine);
        if let Some(writes) = &mut writes {
            writes.collect(machine)?;
        }
        if !setup_complete {
            let wants_ready = work != Workload::InsertedStopped;
            setup_complete = point.guest.marker == work.marker()
                && point.ready == wants_ready
                && (!work.transfer() || point.guest.transfers != 0);
            if point.guest.marker == work.marker() && point.guest.fault != 0 {
                return Err(format!("Guest floppy fault {}", point.guest.fault));
            }
            if !setup_complete {
                if now()? >= setup_deadline {
                    return Err(format!(
                        "Timed out waiting for the floppy workload to start: {point:?}"
                    ));
                }
                continue;
            }
            if work == Workload::EjectedSpinning {
                machine.floppy.drive_mut(0).eject_disk();
                machine.step_cck();
            }
            if work.transfer() {
                static_title(machine)?;
            } else {
                drive_boundary(machine, work)?;
                point = observe(machine);
            }
        }
        if !work.transfer() {
            check_dma_off(machine)?;
            if point.guest.marker != work.marker()
                || point.guest.fault != 0
                || point.guest.transfers != 0
            {
                return Err(
                    "Unexpected workload marker, transfer or fault in an idle drive case".into(),
                );
            }
        }
        let observed_at = match boundary_at {
            Some(at) => at,
            None => now()?,
        };
        let sample = sampler.observe(observed_at, point)?;
        if sampler.sampling_started() && sample_started.is_none() {
            sample_started = Some(observed_at);
            if !work.transfer() {
                report["state_at_start"] = serde_json::to_value(drive_boundary(machine, work)?)
                    .map_err(|error| error.to_string())?;
            }
        }
        if let Some(sample) = sample {
            report["sample"] = json!(sample);
            if let Some(trace) = sampler.take_trace() {
                report["field_boundaries_ns"] = json!(trace);
            }
            if !work.transfer() {
                report["state_at_end"] = serde_json::to_value(drive_boundary(machine, work)?)
                    .map_err(|error| error.to_string())?;
            } else {
                static_title(machine)?;
            }
            break;
        }
        if sample_started.is_some_and(|start| observed_at - start > SAMPLE_TIMEOUT) {
            return Err("Timed out while sampling floppy FPS".into());
        }
    }
    if let Some(writes) = writes {
        verify_write(machine, writes, report, now)?;
    }
    Ok(())
}

pub fn measure(
    name: &str,
    peak: bool,
    now: impl Fn() -> Result<Duration, String>,
) -> Result<Value, String> {
    let work = Workload::parse(name)?;
    let mut machine = prepare(work)?;
    let mut report = json!({});
    report["error"] = json!(run(&mut machine, work, &mut report, &now, peak).err());
    Ok(report)
}

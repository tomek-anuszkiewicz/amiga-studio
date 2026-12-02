#![cfg(all(windows, feature = "desktop-app-tests"))]
#![allow(clippy::unwrap_used, clippy::panic)]

use config::{
    chip_ram::MASK_OCS_DMA_ADDRESS,
    dmal,
    registers::custom_reg::{
        agnus::{REGISTER_DSKPTH, REGISTER_DSKPTL},
        paula::REGISTER_DSKLEN,
    },
    A500Config, VideoStandard,
};
use debugger::DebuggerSession;
use save_state::disk_image::tracks_match_adf;
use save_state::launch::{DeviceKind, MachineSetup};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

const ROM: &str = "tests/kickstarts/kickstart-1.3.rom";
const DISK: &str = "tests/apps/vigilante.adf";
const RAM_BYTES: usize = 512 * 1024;
const WIDTH: usize = 720;
const HEIGHT: usize = 568;
const WRITE_BYTES: usize = 8;
const RTC_UTC: i64 = 631_152_000;
const DMA_ENABLE: u16 = 0x8000;
const WRITE_DIRECTION: u16 = 0x4000;
const COUNT_MASK: u16 = 0x3fff;
const DISK_BLOCK_IRQ: u16 = 0x0002;

const FIRMWARE_RAM: [&str; 2] = ["firmware-chip.bin", "firmware-slow.bin"];
const GAME_RAM: [&str; 2] = ["game-chip.bin", "game-slow.bin"];
const TITLE_RAM: [&str; 2] = ["title-chip.bin", "title-slow.bin"];
const TITLE_FRAME: &str = "title.rgb";
const DMA_CAPTURE: &str = "dma.bin";

#[derive(Deserialize)]
struct Reference {
    title_fields_after_read: u32,
    files: BTreeMap<String, CaptureDigest>,
}

impl Reference {
    fn digest(&self, name: &str) -> &CaptureDigest {
        let digest = self
            .files
            .get(name)
            .unwrap_or_else(|| panic!("Reference fixture entry missing: {name}"));
        assert!(
            digest.sha256.len() == 64
                && digest
                    .sha256
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "Reference fixture {name}: invalid SHA-256"
        );
        digest
    }
}

#[derive(Deserialize, Serialize)]
struct CaptureDigest {
    bytes: usize,
    sha256: String,
}

impl CaptureDigest {
    fn from_bytes(bytes: &[u8]) -> Self {
        Self::from_hash(bytes.len(), &Sha256::digest(bytes))
    }

    fn from_hash(bytes: usize, hash: &[u8]) -> Self {
        Self {
            bytes,
            sha256: hash.iter().map(|byte| format!("{byte:02x}")).collect(),
        }
    }
}

type CaptureDigests = BTreeMap<&'static str, CaptureDigest>;

fn repository() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn evidence_directory() -> tempfile::TempDir {
    let parent = repository().join(".agent/tmp/desktop-floppy-apps");
    fs::create_dir_all(&parent).unwrap();
    tempfile::Builder::new()
        .prefix("vigilante-")
        .tempdir_in(parent)
        .unwrap()
}

fn prepare(input_root: &Path, dir: &Path) {
    let python = std::env::var_os("AMIGA_DESKTOP_APP_PYTHON").unwrap_or_else(|| "python".into());
    let output = Command::new(python)
        .current_dir(repository())
        .arg("tests/apps/vigilante_fixture.py")
        .arg(dir)
        .arg("--input-root")
        .arg(input_root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "Vigilante fixture preparation failed before guest launch. {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn record_ram_digests(
    session: &DebuggerSession,
    digests: &mut CaptureDigests,
    [chip_name, slow_name]: [&'static str; 2],
) {
    let (chip, slow, _, _) = session.machine.physical_memory.storage();
    let slow = slow.as_deref().expect("Missing slow RAM");
    assert_eq!((chip.len(), slow.len()), (RAM_BYTES, RAM_BYTES));
    digests.insert(chip_name, CaptureDigest::from_bytes(chip));
    digests.insert(slow_name, CaptureDigest::from_bytes(slow));
}

fn frame_rgb(session: &DebuggerSession) -> Vec<u8> {
    let frame = &session.machine.denise.frame_builder;
    assert_eq!(
        (frame.width as usize, frame.height as usize),
        (WIDTH, HEIGHT)
    );
    let mut rgb = Vec::with_capacity(WIDTH * HEIGHT * 3);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            rgb.extend_from_slice(&frame.get_pixel(x, y).to_be_bytes()[1..]);
        }
    }
    rgb
}

enum Read {
    Other,
    Checkpoint {
        name: &'static str,
        ram: [&'static str; 2],
        expected_count: usize,
        writes: Vec<(u32, u16)>,
    },
}

fn capture(
    session: &mut DebuggerSession,
    dir: &Path,
    title_fields_after_read: u32,
) -> CaptureDigests {
    let mut digests = CaptureDigests::new();
    let mut dma = Sha256::new();
    let mut dma_writes = 0;
    let mut active = None::<Read>;
    let mut read_number = 0u16;
    let mut game_end = None;
    let mut firmware_seen = false;
    let mut last_field = session.machine.denise.frame_builder.frame_number;
    let limit = u64::from(VideoStandard::Pal.color_clock_hz()) * 48;

    while session.machine.cck < limit {
        let machine = &mut session.machine;
        let address = machine.agnus.dskpt;
        let source = machine.paula.disk_dma_word();
        let armed = machine.paula.dma_armed;
        let instruction = machine.cpu.state.instruction_pc();
        machine.step_cck();

        if let Some(value) = source {
            let read_slot = machine.agnus.hpos.checked_sub(dmal::FIRST_DISK_TRANSFER);
            let valid_slot = read_slot.is_some_and(|slot| {
                slot < dmal::PAIR_BITS * dmal::DISK_SLOT_COUNT as u16
                    && slot % dmal::PAIR_BITS == 0
                    && !machine.agnus.disk_dma_write[usize::from(slot / dmal::PAIR_BITS)]
            });
            let pointer_written = machine
                .agnus
                .mutations
                .due()
                .iter()
                .any(|&(reg, _)| matches!(reg, REGISTER_DSKPTH | REGISTER_DSKPTL));
            assert!(
                !valid_slot || !pointer_written,
                "A guest register write overlaps a disk read slot at CCK {}",
                machine.cck
            );
            if address != machine.agnus.dskpt && !pointer_written {
                let actual = machine.physical_memory.read_chip_word_debug(address);
                assert!(
                    active.is_some()
                        && valid_slot
                        && machine.agnus.chip_ram_blocked
                        && machine.agnus.dskpt == (address.wrapping_add(2) & MASK_OCS_DMA_ADDRESS)
                        && actual == value,
                    "Ambiguous DMA write at CCK {} to ${address:06X}. FIFO ${value:04X}, RAM ${actual:04X}.",
                    machine.cck
                );
                let mut record = [0; WRITE_BYTES];
                record[..2].copy_from_slice(&read_number.to_be_bytes());
                record[2..6].copy_from_slice(&address.to_be_bytes());
                record[6..].copy_from_slice(&value.to_be_bytes());
                dma.update(record);
                dma_writes += 1;
                if let Some(Read::Checkpoint { writes, .. }) = &mut active {
                    writes.push((address, value));
                }
            }
        }

        if let Some(read) = active.take_if(|_| !machine.paula.dma_active) {
            assert_eq!(
                machine.paula.dsklen & COUNT_MASK,
                0,
                "Read {read_number} stopped early"
            );
            assert_ne!(
                machine.paula.interrupts.intreq & DISK_BLOCK_IRQ,
                0,
                "Read {read_number} ended without DSKBLK"
            );
            if let Read::Checkpoint {
                name,
                ram,
                expected_count,
                writes,
            } = read
            {
                assert_eq!(writes.len(), expected_count, "{name} write count");
                for (address, value) in writes {
                    let actual = machine.physical_memory.read_chip_word_debug(address);
                    assert_eq!(actual, value, "{name} completion RAM ${address:06X}");
                }
                println!(
                    "{name} DMA completed at CCK {} after {expected_count} writes",
                    machine.cck
                );
                if name == "firmware" {
                    firmware_seen = true;
                } else {
                    game_end = Some((machine.denise.frame_builder.frame_number, machine.cck));
                }
                record_ram_digests(session, &mut digests, ram);
            }
        }

        let machine = &session.machine;
        let start = machine
            .paula
            .mutations
            .due()
            .iter()
            .find_map(|&(register, value)| {
                (register == REGISTER_DSKLEN
                    && armed
                    && value & (DMA_ENABLE | WRITE_DIRECTION) == DMA_ENABLE)
                    .then_some(value)
            });
        if let Some(length) = start {
            assert!(
                active.is_none() && game_end.is_none(),
                "Unexpected DMA read at CCK {}",
                machine.cck
            );
            assert!(machine.paula.dma_active, "Read did not activate");
            read_number += 1;
            let drive = &machine.floppy.drive(0);
            let surface = 2 * drive.cylinder + drive.side;
            let checkpoint = match (
                instruction,
                length,
                surface,
                machine.agnus.dskpt,
                drive.selected,
            ) {
                (0xFEA22E, 0x9CBE, 0, 0x2064, true) => Some(("firmware", FIRMWARE_RAM, 7357)),
                (0x0006F8, 0x9774, 78, 0x2110, true) => Some(("game", GAME_RAM, 6004)),
                _ => None,
            };
            active = Some(match checkpoint {
                Some((name, ram, expected_count)) => Read::Checkpoint {
                    name,
                    ram,
                    expected_count,
                    writes: Vec::with_capacity(expected_count),
                },
                None => Read::Other,
            });
        }

        let field = machine.denise.frame_builder.frame_number;
        if field != last_field {
            last_field = field;
            if let Some((end_field, end_cck)) = game_end {
                if field >= end_field + u64::from(title_fields_after_read) {
                    let instruction = machine.cpu.state.instruction_pc();
                    assert!(
                        firmware_seen
                            && (0x7070..=0x708A).contains(&instruction)
                            && !machine.floppy.drive(0).selected,
                        "Vigilante did not reach its title wait at field {field}, PC ${instruction:06X}"
                    );
                    println!(
                        "Title field {field}, PC ${instruction:06X}, CCK {} (+{} after DMA completion)",
                        machine.cck,
                        machine.cck - end_cck
                    );
                    record_ram_digests(session, &mut digests, TITLE_RAM);
                    digests.insert(
                        DMA_CAPTURE,
                        CaptureDigest::from_hash(dma_writes * WRITE_BYTES, &dma.finalize()),
                    );
                    fs::write(dir.join(TITLE_FRAME), frame_rgb(session)).unwrap();
                    return digests;
                }
            }
        }
    }
    let machine = &session.machine;
    fs::write(dir.join("last-field.rgb"), frame_rgb(session)).unwrap();
    panic!(
        "Title checkpoint not reached. CCK {}, PC ${:06X}, {read_number} disk reads started. See last-field.rgb.",
        machine.cck,
        machine.cpu.state.instruction_pc()
    );
}

fn run(input_root: &Path, title_fields_after_read: u32) -> (PathBuf, CaptureDigests) {
    let started = Instant::now();
    let dir = evidence_directory().keep();
    println!("[INFO] Vigilante evidence directory: {}", dir.display());
    prepare(input_root, &dir);
    let rom = fs::read(dir.join("kickstart.rom")).unwrap();
    let disk = fs::read(dir.join("mounted.adf")).unwrap();
    let mut session = MachineSetup {
        config: A500Config::standard_1mb(VideoStandard::Pal),
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true, false, false, false],
        rom: rom.clone(),
        disks: [Some(disk.clone()), None, None, None],
    }
    .prepare()
    .unwrap();
    let machine = &mut session.machine;
    machine.rtc.set_time(RTC_UTC);
    machine.floppy.drive_mut(0).write_protected = true;
    let (chip, slow, fast, _) = machine.physical_memory.storage();
    assert_eq!(machine.cck, 0);
    assert!(fast.is_none());
    let slow = slow.as_deref().unwrap();
    assert_eq!((chip.len(), slow.len()), (RAM_BYTES, RAM_BYTES));
    assert!(chip.iter().chain(slow).all(|&byte| byte == 0));
    assert_eq!(
        tracks_match_adf(&machine.floppy.drive(0), &disk),
        Some(true)
    );
    let digests = capture(&mut session, &dir, title_fields_after_read);
    fs::write(
        dir.join("digests.json"),
        serde_json::to_vec_pretty(&digests).unwrap(),
    )
    .unwrap();
    let drive = &session.machine.floppy.drive(0);
    assert!(drive.write_protected);
    assert_eq!(tracks_match_adf(drive, &disk), Some(true));
    for (path, expected) in [
        (dir.join("mounted.adf"), &disk),
        (input_root.join(DISK), &disk),
        (dir.join("kickstart.rom"), &rom),
        (input_root.join(ROM), &rom),
    ] {
        compare_bytes(
            &path.display().to_string(),
            expected,
            &fs::read(&path).unwrap(),
        );
    }
    println!(
        "[INFO] EXT-06 native cold boot elapsed {:.2?}",
        started.elapsed()
    );
    (dir, digests)
}

fn compare_digest(name: &str, expected: &CaptureDigest, actual: &CaptureDigest) {
    assert_eq!(actual.bytes, expected.bytes, "{name}: byte length");
    assert_eq!(actual.sha256, expected.sha256, "{name}: SHA-256 mismatch");
}

fn compare_bytes(name: &str, expected: &[u8], actual: &[u8]) {
    assert_eq!(expected.len(), actual.len(), "{name}: byte length");
    let Some(offset) = expected
        .iter()
        .zip(actual)
        .position(|(left, right)| left != right)
    else {
        return;
    };
    if name == TITLE_FRAME {
        let pixel = offset / 3;
        let range = pixel * 3..(pixel + 1) * 3;
        panic!(
            "Title pixel ({}, {}): expected {:?}, got {:?}",
            pixel % WIDTH,
            pixel / WIDTH,
            &expected[range.clone()],
            &actual[range]
        );
    }
    panic!(
        "{name} at ${offset:06X}: expected ${:02X}, got ${:02X}",
        expected[offset], actual[offset]
    );
}

#[test]
#[ignore = "requires private media and the accepted Vigilante reference"]
fn vigilante() {
    let baseline = std::env::var_os("AMIGA_VIGILANTE_BASELINE").map_or_else(
        || repository().join(".agent/tmp/vigilante/reference"),
        PathBuf::from,
    );
    let manifest = baseline.join("manifest.json");
    let bytes = fs::read(&manifest).unwrap_or_else(|error| {
        panic!(
            "Vigilante reference fixture {}: {error}",
            manifest.display()
        )
    });
    let reference: Reference =
        serde_json::from_slice(&bytes).expect("Invalid Vigilante reference manifest");
    assert!(
        (1..=50).contains(&reference.title_fields_after_read),
        "Invalid reference title field offset"
    );
    let mut expected = BTreeMap::new();
    for name in [FIRMWARE_RAM, GAME_RAM, TITLE_RAM].into_iter().flatten() {
        let digest = reference.digest(name);
        assert_eq!(
            digest.bytes, RAM_BYTES,
            "Reference fixture {name}: capture length"
        );
        expected.insert(name, digest);
    }
    let dma = reference.digest(DMA_CAPTURE);
    assert!(
        dma.bytes > 0 && dma.bytes.is_multiple_of(WRITE_BYTES),
        "Reference fixture {DMA_CAPTURE}: incomplete DMA records"
    );
    expected.insert(DMA_CAPTURE, dma);

    let frame_path = baseline.join(TITLE_FRAME);
    let frame = fs::read(&frame_path)
        .unwrap_or_else(|error| panic!("Reference fixture {}: {error}", frame_path.display()));
    assert_eq!(
        frame.len(),
        WIDTH * HEIGHT * 3,
        "Reference fixture {TITLE_FRAME}: capture length"
    );
    compare_digest(
        "Reference fixture title.rgb",
        reference.digest(TITLE_FRAME),
        &CaptureDigest::from_bytes(&frame),
    );

    let (output, actual) = run(repository(), reference.title_fields_after_read);
    for (name, digest) in expected {
        compare_digest(name, digest, &actual[name]);
    }
    compare_bytes(
        TITLE_FRAME,
        &frame,
        &fs::read(output.join(TITLE_FRAME)).unwrap(),
    );
}

#[test]
#[ignore = "diagnostic capture for reference qualification, not an acceptance test"]
fn vigilante_capture() {
    let fields = std::env::var("AMIGA_VIGILANTE_TITLE_FIELDS")
        .expect("Set the diagnostic field offset from the final game read")
        .parse::<u32>()
        .expect("Expected a decimal field offset");
    assert!((1..=50).contains(&fields));
    let input_root = std::env::var_os("AMIGA_VIGILANTE_INPUT_ROOT")
        .map_or_else(|| repository().to_path_buf(), PathBuf::from);
    run(&input_root, fields);
}

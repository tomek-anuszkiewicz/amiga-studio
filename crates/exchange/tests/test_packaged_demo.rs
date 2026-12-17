//! Run the packaged demo guest with changes to its original disk image.

#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::unwrap_used)]

use config::A500Config;
use machine_loop::A500Machine;
use save_state::machine::{DeviceKind, MachineSetup, PreparedDisk};

#[path = "../../save_state/tests/support/sector_disk.rs"]
mod sector_disk;
use std::fs;
use std::path::Path;

const DEMO_LIBRARY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/browser_demo/library"
);

fn demo_media() -> (Vec<u8>, Vec<u8>) {
    let library = Path::new(DEMO_LIBRARY);
    (
        fs::read(library.join("kickstarts/Disk Patrol.rom")).unwrap(),
        fs::read(library.join("Disk Patrol/disks/Disk Patrol Board.adf")).unwrap(),
    )
}

fn setup(rom: Vec<u8>, disk: Vec<u8>) -> MachineSetup {
    let config = A500Config::default();
    let tracks = sector_disk::tracks(config.video_standard(), &disk);
    MachineSetup {
        config,
        ports: [DeviceKind::Mouse, DeviceKind::Joystick],
        drives: [true, true, false, false],
        rom,
        disks: [
            Some(PreparedDisk::from_tracks(tracks, None).unwrap()),
            None,
            None,
            None,
        ],
    }
}

fn run_fields(machine: &mut A500Machine, fields: usize) {
    for _ in 0..fields {
        machine.run_slice(72_000);
    }
}

fn pixel(machine: &A500Machine, x: usize, y: usize) -> u32 {
    let screen = &machine.memory_bus.denise.frame_builder;
    screen.frame_buffer()[y * screen.row_stride() + x]
}

#[test]
fn changing_the_adf_sector_changes_the_screen_with_the_same_demo_rom() {
    let (rom, original_disk) = demo_media();
    for (first_cell, color, first_word) in [(1, 0xFF22_4488, 0x0102), (3, 0xFF44_77CC, 0x0302)] {
        let mut disk = original_disk.clone();
        disk[0] = first_cell;
        let mut machine = setup(rom.clone(), disk).prepare().unwrap().machine;
        machine.run();
        run_fields(&mut machine, 40);
        assert!(!machine.cpu.state.is_halted());
        assert_eq!(
            machine.memory_bus.memory.read_chip_word_debug(0x5500),
            first_word
        );
        assert_eq!(
            machine.memory_bus.memory.read_chip_word_debug(0x5502),
            0x0300
        );
        assert_eq!(pixel(&machine, 138, 118), color);
        assert_eq!(pixel(&machine, 170, 118), 0xFF33_66AA);
        assert_eq!(pixel(&machine, 202, 118), 0xFF44_77CC);

        let background = pixel(&machine, 80, 80);
        let ship = machine.memory_bus.memory.read_chip_word_debug(0x6100);
        machine
            .game_ports
            .set_joystick(1, [true, false, true, false, false, false]);
        run_fields(&mut machine, 10);
        let moved = machine.memory_bus.memory.read_chip_word_debug(0x6100);
        assert!((moved >> 8) < (ship >> 8));
        assert!((moved & 0xFF) < (ship & 0xFF));
        assert_ne!(pixel(&machine, 80, 80), background);

        machine
            .game_ports
            .set_joystick(1, [false, false, false, false, true, false]);
        run_fields(&mut machine, 5);
        let shot = machine.memory_bus.memory.read_chip_word_debug(0x6140);
        assert_eq!(shot & 0xFF, moved & 0xFF);
        assert!(shot >> 8 < moved >> 8);
        let projectile_color = 0xFFFF_FFDD;
        assert!((220..244).any(|y| (330..340).any(|x| pixel(&machine, x, y) == projectile_color)));
    }
}

#![allow(dead_code)]

use super::drive::{FloppyDisk, FloppyInputs, ScheduledFloppy, Track};

pub fn capture(floppy: &mut ScheduledFloppy, update: impl FnOnce(&mut FloppyInputs)) {
    let pins = floppy.pins;
    let mut inputs = pins.incoming.unwrap_or(FloppyInputs {
        control: pins.control_input,
        write_data_high: pins.write_data_high,
        write_enable_high: pins.write_enable_high,
    });
    update(&mut inputs);
    floppy.capture_inputs(inputs);
}

pub fn spin_to_index(controller: &mut ScheduledFloppy, standard: config::VideoStandard) {
    capture(controller, |inputs| inputs.control = 0x7f);
    controller.step_cck();
    capture(controller, |inputs| inputs.control = 0x77);
    let hz = standard.color_clock_hz();
    for _ in 0..hz.div_ceil(2) {
        controller.step_cck();
    }
    assert!(controller.drive(0).is_ready());
    let found_index = (0..hz / 5).any(|_| {
        let high = controller.pins.index_high;
        controller.step_cck();
        high && !controller.pins.index_high
    });
    assert!(found_index, "no INDEX crossing at full speed");
}

pub fn nominal_disk() -> FloppyDisk {
    let tracks = [0, 1].map(|side| {
        let bytes = if side == 0 {
            include_bytes!("../fixtures/zero_sector_surface_0.bin")
        } else {
            include_bytes!("../fixtures/zero_sector_surface_1.bin")
        };
        Track::from_nominal_cells(bytes).unwrap()
    });
    let tracks = (0..160)
        .map(|surface| tracks[surface % 2].clone())
        .collect();
    FloppyDisk::from_tracks(tracks).unwrap()
}

pub fn disk_with_tracks(tracks: impl IntoIterator<Item = Track>) -> FloppyDisk {
    let mut tracks: Vec<_> = tracks.into_iter().collect();
    let silent = Track::from_nominal_cells(&[0; 12_500]).unwrap();
    tracks.resize(160, silent);
    FloppyDisk::from_tracks(tracks).unwrap()
}

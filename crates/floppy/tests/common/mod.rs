#![allow(dead_code)]

use super::drive::{
    FloppyDisk, FloppyInputs, ScheduledFloppy, Track, TrackTiming, TRACKS_PER_DISK,
};
use config::floppy_geometry::nominal_turn_cck;

const SECTOR_FIXTURES: [&[u8]; 2] = [
    include_bytes!("../fixtures/zero_sector_surface_0.bin"),
    include_bytes!("../fixtures/zero_sector_surface_1.bin"),
];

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

/// Sample the mounted track from INDEX through one complete turn.
pub fn track_impulses(track: &Track, clock_hz: u32) -> Vec<u32> {
    let clock_hz = match track.timing() {
        TrackTiming::Silent => return Vec::new(),
        TrackTiming::Grid { clock_hz } => clock_hz,
        TrackTiming::Uniform => clock_hz,
    };
    (0..nominal_turn_cck(clock_hz))
        .filter(|&tick| track.pulse_at(tick, clock_hz))
        .collect()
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

pub fn nominal_disk() -> Result<FloppyDisk, String> {
    let [lower, upper] =
        SECTOR_FIXTURES.map(|packed| Track::from_packed_revolution(100_000, packed.to_vec()));
    alternating_surfaces(lower?, upper?)
}

pub fn pal_sector_disk() -> Result<FloppyDisk, String> {
    let clock = config::VideoStandard::Pal.color_clock_hz();
    let [lower, upper] = SECTOR_FIXTURES.map(|fixture| {
        // The fixtures end in an MFM gap. Extend it to the PAL cell count.
        let mut packed = fixture.to_vec();
        packed.resize(12_668, 0xaa);
        packed[12_667] &= 0xe0;
        Track::from_grid_cells(clock, packed)
    });
    alternating_surfaces(lower?, upper?)
}

fn alternating_surfaces(lower: Track, upper: Track) -> Result<FloppyDisk, String> {
    let tracks = [lower, upper];
    FloppyDisk::from_tracks(
        (0..TRACKS_PER_DISK)
            .map(|surface| tracks[surface % tracks.len()].clone())
            .collect(),
    )
}

pub fn disk_with_tracks(tracks: impl IntoIterator<Item = Track>) -> Result<FloppyDisk, String> {
    let mut tracks: Vec<_> = tracks.into_iter().collect();
    let silent = Track::silent();
    tracks.resize(160, silent);
    FloppyDisk::from_tracks(tracks)
}

pub fn next_index(controller: &mut ScheduledFloppy, standard: config::VideoStandard) {
    assert!((0..=standard.color_clock_hz() / 5).any(|_| {
        let high = controller.pins.index_high;
        controller.step_cck();
        high && !controller.pins.index_high
    }));
}

pub fn expect_no_changes(floppy: &mut ScheduledFloppy) {
    let mut collected = 0;
    floppy.collect_changed_tracks(|_| collected += 1);
    assert_eq!(collected, 0);
}

/// Present a write to side zero after reset. The caller steps to accept the sample.
pub fn prepare_lower_head_write(floppy: &mut ScheduledFloppy) {
    capture(floppy, |pins| pins.control = 0x7d);
    floppy.step_cck();
    capture(floppy, |pins| {
        pins.control = 0x75;
        pins.write_enable_high = false;
        pins.write_data_high = false;
    });
}

pub fn write_both_heads(floppy: &mut ScheduledFloppy) {
    prepare_lower_head_write(floppy);
    floppy.step_cck();
    capture(floppy, |pins| pins.control = 0x71);
    floppy.step_cck();
}

/// Advance the travelling head one cylinder and bypass only its settling delay.
pub fn seek_inward_and_reset(floppy: &mut ScheduledFloppy) {
    let cylinder = floppy.drive(0).cylinder;
    capture(floppy, |pins| {
        pins.control = 0x74;
        pins.write_enable_high = true;
    });
    floppy.step_cck();
    capture(floppy, |pins| pins.control = 0x75);
    for _ in 0..10_641 {
        floppy.step_cck();
    }
    assert_eq!(floppy.drive(0).cylinder, cylinder + 1);
    floppy.reset();
}

pub fn short_raw_disk() -> Result<FloppyDisk, String> {
    let raw = Track::from_packed_revolution(8, vec![0x80])?;
    disk_with_tracks((0..TRACKS_PER_DISK).map(|_| raw.clone()))
}

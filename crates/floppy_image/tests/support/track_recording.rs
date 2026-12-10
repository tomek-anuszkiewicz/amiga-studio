//! Spin prepared tracks to INDEX and observe their sampled bits and recordings.

#![allow(dead_code)]

use super::common::capture;
use super::recording::{FloppyRecording, RecordingFormat};
use config::VideoStandard;
use floppy::ScheduledFloppy;

pub fn take_changes(
    controller: &mut ScheduledFloppy,
    source: &[u8],
) -> Result<Vec<FloppyRecording>, String> {
    let format = RecordingFormat::from_bytes(source)?;
    Ok(controller
        .take_floppy_recordings()
        .map(|gate| format.interpret(gate)))
}

pub fn nominal_index(controller: &mut ScheduledFloppy, standard: VideoStandard) {
    capture(controller, |inputs| inputs.control = 0x7f);
    controller.step_cck();
    capture(controller, |inputs| inputs.control = 0x77);
    for _ in 0..standard.color_clock_hz().div_ceil(2) {
        controller.step_cck();
    }
    assert!(controller.drive(0).is_ready());
    next_index(controller, standard);
}

pub fn next_index(controller: &mut ScheduledFloppy, standard: VideoStandard) {
    assert!((0..=standard.color_clock_hz() / 5).any(|_| {
        let high = controller.pins.index_high;
        controller.step_cck();
        high && !controller.pins.index_high
    }));
}

pub fn set_bit(bytes: &mut [u8], index: usize, value: bool) {
    let mask = 0x80 >> (index % 8);
    if value {
        bytes[index / 8] |= mask;
    } else {
        bytes[index / 8] &= !mask;
    }
}

pub fn bit(bytes: &[u8], index: u32) -> bool {
    bytes[(index / 8) as usize] & (0x80 >> (index % 8)) != 0
}

pub fn read_one_turn(
    controller: &mut ScheduledFloppy,
    count: u32,
    standard: VideoStandard,
) -> Vec<u8> {
    let lap = u64::from(standard.color_clock_hz() / 5);
    let mut next_bit = 0;
    let mut bytes = vec![0; count.div_ceil(8) as usize];
    for tick in 1..=lap {
        controller.step_cck();
        if tick == (u64::from(next_bit + 1) * lap).div_ceil(u64::from(count)) {
            set_bit(
                &mut bytes,
                next_bit as usize,
                !controller.pins.read_data_high,
            );
            next_bit += 1;
        } else {
            assert!(
                controller.pins.read_data_high,
                "unexpected transition at tick {tick}"
            );
        }
    }
    assert_eq!(next_bit, count);
    bytes
}

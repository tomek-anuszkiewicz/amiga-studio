#![allow(clippy::unwrap_used)]

#[path = "../benchmark/sample.rs"]
mod sample;

use sample::{observe_guest, Guest, Observation, Sampler, READ_MARKER, WRITE_MARKER};
use std::time::Duration;

fn observation(field: u64, transfers: u16) -> Observation {
    Observation {
        field,
        guest: Guest {
            marker: READ_MARKER,
            transfers,
            fault: 0,
            write_idle: false,
        },
        ready: true,
    }
}

#[test]
fn transfer_sampling_waits_for_ready_and_progress_then_uses_actual_boundaries() {
    let at = Duration::from_millis;
    let mut sampler = Sampler::new(Some(READ_MARKER));
    let before_ready = Observation {
        ready: false,
        ..observation(50, 1)
    };
    assert!(sampler.observe(at(0), before_ready).unwrap().is_none());
    assert!(sampler
        .observe(at(975), observation(60, 0))
        .unwrap()
        .is_none());
    assert!(sampler
        .observe(at(1000), observation(62, 1))
        .unwrap()
        .is_none());
    assert!(sampler
        .observe(at(1999), observation(164, 10))
        .unwrap()
        .is_none());
    assert!(!sampler.sampling_started());
    assert!(sampler
        .observe(at(2007), observation(166, 11))
        .unwrap()
        .is_none());
    assert!(sampler.sampling_started());
    assert!(sampler
        .observe(at(4037), observation(336, 31))
        .unwrap()
        .is_none());
    let result = sampler
        .observe(at(6047), observation(536, 49))
        .unwrap()
        .unwrap();
    assert_eq!(
        (result.start.field, result.midpoint.field, result.end.field),
        (166, 336, 536)
    );
    assert_eq!(
        (
            result.start.guest.transfers,
            result.midpoint.guest.transfers,
            result.end.guest.transfers
        ),
        (11, 31, 49)
    );
    assert_eq!(result.midpoint_seconds, 2.03);
    assert_eq!(result.seconds, 4.04);
    assert_eq!(result.fields, 370);
    assert_eq!(result.fps, 370.0 / 4.04);
}

#[test]
fn transfer_sampling_rejects_stalled_progress_in_either_half() {
    let at = Duration::from_millis;
    for stalled_at_midpoint in [false, true] {
        let mut sampler = Sampler::new(Some(READ_MARKER));
        sampler.observe(at(0), observation(1, 1)).unwrap();
        sampler.observe(at(1000), observation(100, 8)).unwrap();
        let midpoint = sampler.observe(
            at(3000),
            observation(300, if stalled_at_midpoint { 8 } else { 23 }),
        );
        let error = if stalled_at_midpoint {
            midpoint.unwrap_err()
        } else {
            assert!(midpoint.unwrap().is_none());
            sampler.observe(at(5000), observation(500, 23)).unwrap_err()
        };
        assert!(error.contains("No successful transfers"));
    }

    let mut sampler = Sampler::new(Some(READ_MARKER));
    sampler.observe(at(0), observation(1, 1)).unwrap();
    sampler.observe(at(1000), observation(100, 8)).unwrap();
    sampler.observe(at(3000), observation(300, 23)).unwrap();
    let error = sampler.observe(at(5000), observation(300, 50)).unwrap_err();
    assert!(error.contains("No completed PAL fields"));
}

#[test]
fn incomplete_boundaries_and_backwards_time_fail_and_idle_sampling_requires_fields() {
    let at = Duration::from_millis;
    for late_midpoint in [false, true] {
        let mut sampler = Sampler::new(None);
        sampler.observe(at(0), observation(1, 0)).unwrap();
        sampler.observe(at(1000), observation(100, 0)).unwrap();
        if late_midpoint {
            let error = sampler.observe(at(3340), observation(300, 0)).unwrap_err();
            assert!(error.contains("missed the midpoint"));
        } else {
            assert!(sampler
                .observe(at(3000), observation(300, 0))
                .unwrap()
                .is_none());
            let error = sampler.observe(at(5340), observation(500, 0)).unwrap_err();
            assert!(error.contains("missed the end"));
        }
    }

    let mut sampler = Sampler::new(None);
    sampler.observe(at(0), observation(1, 0)).unwrap();
    sampler.observe(at(1000), observation(100, 0)).unwrap();
    let error = sampler.observe(at(3000), observation(100, 0)).unwrap_err();
    assert!(error.contains("No completed PAL fields"));

    let mut sampler = Sampler::new(None);
    sampler.observe(at(0), observation(1, 0)).unwrap();
    sampler.observe(at(1000), observation(100, 0)).unwrap();
    sampler.observe(at(1500), observation(150, 0)).unwrap();
    let error = sampler.observe(at(1499), observation(151, 0)).unwrap_err();
    assert_eq!(error, "The floppy sample clock moved backwards");
}

#[test]
fn guest_observation_reads_the_write_signature_counter_fault_and_pause_flag() {
    let guest = observe_guest(|address| match address {
        0x3000 => 0x4652,
        0x3002 => 23,
        0x3004 => 2,
        0x3006 => 1,
        _ => 0xffff,
    });
    assert_eq!(guest.marker, WRITE_MARKER);
    assert_eq!(guest.transfers, 23);
    assert_eq!(guest.fault, 2);
    assert!(guest.write_idle);
    let mut sampler = Sampler::new(Some(WRITE_MARKER));
    let result = sampler.observe(
        Duration::ZERO,
        Observation {
            field: 12,
            guest,
            ready: true,
        },
    );
    assert_eq!(result.unwrap_err(), "Guest floppy fault 2");

    let mut sampler = Sampler::new(Some(READ_MARKER));
    sampler.observe(Duration::ZERO, observation(1, 1)).unwrap();
    sampler
        .observe(Duration::from_secs(1), observation(100, 8))
        .unwrap();
    let mut wrong_program = observation(300, 23);
    wrong_program.guest.marker = WRITE_MARKER;
    let error = sampler
        .observe(Duration::from_secs(3), wrong_program)
        .unwrap_err();
    assert_eq!(
        error,
        "DF0 or the guest transfer workload stopped during the sample"
    );
}

#[test]
fn peak_sampler_uses_the_first_completed_midpoint_and_overshoot_fields() {
    let at = Duration::from_millis;
    let mut sampler = Sampler::new(Some(READ_MARKER)).with_peak();
    assert!(sampler.observe(at(0), observation(3, 1)).unwrap().is_none());
    assert!(sampler
        .observe(at(1_002), observation(4, 2))
        .unwrap()
        .is_none());
    for elapsed in (1_102..=24_902).step_by(100) {
        let fields = (elapsed - 1002) / 100;
        assert!(sampler
            .observe(at(elapsed), observation(4 + fields, 2 + fields as u16))
            .unwrap()
            .is_none());
    }
    let sample = sampler
        .observe(at(25_003), observation(244, 242))
        .unwrap()
        .unwrap();
    let trace = sampler.take_trace().unwrap();
    assert_eq!(sample.start.field, 4);
    assert_eq!(sample.midpoint.field, 124);
    assert_eq!(sample.end.field, 244);
    assert_eq!(trace.len(), 241);
    assert_eq!(trace.first(), Some(&(4, 0)));
    assert_eq!(trace.last(), Some(&(244, 24_001_000_000)));
}

#[test]
fn peak_sampler_rejects_an_unobserved_field_even_when_guest_progress_continues() {
    let mut sampler = Sampler::new(Some(READ_MARKER)).with_peak();
    let at = Duration::from_millis;
    sampler.observe(at(0), observation(3, 1)).unwrap();
    sampler.observe(at(1_000), observation(4, 2)).unwrap();
    let error = sampler.observe(at(1_100), observation(6, 3)).err().unwrap();
    assert!(error.contains("Missing completed field"));
}

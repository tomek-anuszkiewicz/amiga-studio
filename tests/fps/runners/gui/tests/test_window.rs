use super::progress;
use crate::mixed_load_fps::window::{Boot, Progress, Sampler};
use std::time::Duration;

#[test]
fn requires_two_matching_clear_observations_and_valid_final_progress() {
    let mut boot = Boot::default();
    let first = progress(40, 20, 100);
    let later = progress(41, 21, 110);
    let fault = Progress {
        fault: 0xbad,
        ..later
    };

    assert_eq!(boot.observe(true, first).unwrap(), None);
    assert_eq!(boot.observe(false, later).unwrap(), None);
    assert_eq!(boot.observe(true, later).unwrap(), None);
    assert_eq!(boot.observe(true, first).unwrap(), None);
    assert!(boot.observe(true, fault).is_err());
    assert!(later.advances(first));
    assert!(!fault.advances(first));
    assert!(!first.advances(later));
    assert!(!Progress {
        cck: first.cck,
        ..later
    }
    .advances(first));
    assert!(!Progress {
        field_number: first.field_number,
        ..later
    }
    .advances(first));
    assert!(!Progress {
        fields: first.fields,
        ..later
    }
    .advances(first));
    assert!(!Progress {
        work_loops: first.work_loops,
        ..later
    }
    .advances(first));
}

#[test]
fn counts_fields_across_sparse_status_reads_and_times_the_final_stall() {
    let mut sampler = Sampler::new(960);
    assert_eq!(sampler.observe(966, 49.0).unwrap(), None);
    assert_eq!(
        sampler.observe(1_000, 51.0).unwrap(),
        Some(Duration::from_secs(10))
    );
    for (field, now, seconds_until_end) in [
        (1_000, 52.0, 9.0),
        (1_030, 54.0, 7.0),
        (1_120, 58.0, 3.0),
        (1_120, 60.5, 0.5),
    ] {
        assert_eq!(
            sampler.observe(field, now).unwrap(),
            Some(Duration::from_secs_f64(seconds_until_end))
        );
        assert!(sampler.sample.is_none());
    }
    assert_eq!(sampler.observe(1_120, 61.5).unwrap(), None);
    let sample = sampler.sample;
    assert_eq!(
        serde_json::to_value(sample).unwrap(),
        serde_json::json!({
            "warmup_start_field": 960,
            "start_field": 1_000,
            "end_field": 1_120,
            "seconds": 10.5,
            "speed": 4.0,
        })
    );
    assert_eq!(sampler.observe(1_150, 65.0).unwrap(), None);
    assert_eq!(sampler.sample, sample);
}

#[test]
fn rejects_a_regressing_owner_field_count_in_warmup_or_timing() {
    for last_field in [120, 180] {
        let mut sampler = Sampler::new(100);
        sampler.observe(last_field, 1.0).unwrap();
        assert_eq!(
            sampler.observe(last_field - 1, 2.0),
            Err("The owner's completed-field counter went backwards".into())
        );
        assert!(sampler.sample.is_none());
    }
}

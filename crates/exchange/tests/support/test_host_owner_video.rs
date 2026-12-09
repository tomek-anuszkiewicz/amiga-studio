#![allow(clippy::unwrap_used, clippy::panic)]

use super::host_session;
use super::video_read::{InspectPicture, VideoRead};

use crate::host_commands::{HostCommand, HostStatus};
use crate::host_owner::MachineOwner;
use crate::host_video::{FrameInfo, VideoExchange};
use config::VideoStandard;
use host_session::session;
use machine_loop::denise::frame_builder::FRAME_BUFFER_CAPACITY;

fn start_accelerated_playback(
    standard: VideoStandard,
    speed: u64,
    interlace: bool,
) -> (MachineOwner, VideoExchange, FrameInfo) {
    let variant = (standard, speed, interlace);
    let mut source = session(standard);
    if interlace {
        assert!(source.machine.memory_bus().write_custom_word(
            config::custom_reg::denise::REGISTER_BPLCON0,
            config::mask::bplcon0::BIT_LACE,
            "CPU"
        ));
    }
    source.machine.step_frame();
    // Start late in the next field so the first opportunity has a fresh pair
    // even when a host period is slightly shorter than the guest field period.
    source
        .machine
        .step_cycles(7 * u64::from(source.machine.agnus.field_ccks()) / 8);
    assert!(source.machine.denise.sync.field_started(), "{variant:?}");
    let frame = &source.machine.denise.frame_builder;
    assert_eq!(frame.interlaced, interlace, "{variant:?}");
    let first_odd = frame.field_odd;
    let mut owner =
        MachineOwner::from_debugger(*source, crate::host_commands::ViewMode::ScreenOnly);
    let video = MachineOwner::new_video_exchange();
    let initial = owner.status();
    let generation = initial.generation;
    assert!(!owner.publish(&video).unwrap());
    owner
        .execute(initial.request(0, HostCommand::CurrentPicture { cck: initial.cck }))
        .value
        .unwrap();
    assert!(owner.publish(&video).unwrap(), "{variant:?}");
    let VideoRead::Frame(initial_picture) = video.try_consume(generation, |info, _| info).unwrap()
    else {
        panic!("{variant:?}: initial inspection was not published");
    };
    assert_eq!(initial_picture.field_number, initial.field_number);
    assert_eq!(initial_picture.cck, initial.cck);
    assert!(!initial_picture.complete);
    assert_eq!(initial_picture.publication, initial.publication + 1);
    assert_eq!(
        (initial_picture.interlaced, initial_picture.field_odd),
        (interlace, first_odd)
    );

    for id in 0..speed.ilog2() {
        assert!(owner
            .execute(initial.request(u64::from(id), HostCommand::Faster))
            .value
            .is_ok());
    }
    let run = owner.execute(initial.request(3, HostCommand::Run));
    assert!(run.value.is_ok() && run.status.running, "{variant:?}");
    assert_eq!(run.status.speed, speed as f64);
    (owner, video, initial_picture)
}

fn completed_interlaced_field_odd(owner: &mut MachineOwner, status: HostStatus) -> bool {
    let machine = &owner.machine;
    assert_eq!(machine.cck, status.cck);
    assert!(machine.denise.frame_cursor.field_finished);
    let field = machine.denise.frame_builder.completed_field.unwrap();
    assert!(field.interlaced && field.uniform);
    field.odd
}

fn accelerated_publication(standard: VideoStandard, period: f64, speed: u64, interlace: bool) {
    let variant = (standard, speed, interlace);
    let (mut owner, video, initial) = start_accelerated_playback(standard, speed, interlace);
    let mut newest_picture = None;
    let mut first_half = None;
    let mut publication = initial.publication;
    let mut previous_field = initial.field_number;
    let mut previous_completion_cck = initial.cck;
    const TICKS_PER_PERIOD: u32 = 24;
    for tick in 0..=2 * TICKS_PER_PERIOD {
        let now = period * (f64::from(tick) / f64::from(TICKS_PER_PERIOD));
        owner.advance(now, || 0.0);
        let status = owner.status();
        assert!(status.running, "{variant:?} at tick {tick}");
        if status.field_number != previous_field {
            assert_eq!(status.field_number, previous_field + 1, "{variant:?}");
            assert!(status.cck > previous_completion_cck, "{variant:?}");
            previous_field = status.field_number;
            previous_completion_cck = status.cck;
            if interlace {
                let odd = completed_interlaced_field_odd(&mut owner, status);
                if previous_field == initial.field_number + 1 {
                    assert_eq!(odd, initial.field_odd, "{variant:?}");
                }
                if let Some(first_odd) = first_half.take() {
                    assert_ne!(odd, first_odd, "{variant:?} at field {previous_field}");
                    newest_picture = Some((previous_field, status.cck, odd));
                } else {
                    first_half = Some(odd);
                }
            } else {
                newest_picture = Some((previous_field, status.cck, false));
            }
        }
        let selected = owner.publish(&video).unwrap();
        let picture = video
            .try_consume(initial.generation, |info, _| info)
            .unwrap();
        if tick > 0 && tick % TICKS_PER_PERIOD == 0 {
            let expected_fields = u64::from(tick / TICKS_PER_PERIOD) * speed;
            let completed_fields = previous_field - initial.field_number;
            assert!(
                (expected_fields..=expected_fields + 1).contains(&completed_fields),
                "{variant:?} at tick {tick}: completed {completed_fields} fields, expected {expected_fields} plus at most one from the starting phase"
            );
            let Some((field_number, cck, odd)) = newest_picture.take() else {
                panic!("{variant:?} at tick {tick}: missing a fresh field or pair");
            };
            assert!(selected, "{variant:?} at tick {tick}");
            let VideoRead::Frame(info) = picture else {
                panic!("{variant:?} at tick {tick}: expected a picture, received {picture:?}");
            };
            publication += 1;
            assert_eq!(
                (info.field_number, info.cck, info.complete),
                (field_number, cck, true),
                "{variant:?} at tick {tick}"
            );
            assert_eq!((info.interlaced, info.field_odd), (interlace, odd));
            assert_eq!(info.publication, publication);
        } else {
            assert!(!selected, "{variant:?} at tick {tick}");
            assert_eq!(picture, VideoRead::Pending, "{variant:?} at tick {tick}");
        }
        assert_eq!(owner.status().publication, publication);
    }
}

#[test]
fn pal_acceleration_publishes_the_latest_complete_picture_at_each_opportunity() {
    for speed in [2, 4] {
        for interlace in [false, true] {
            accelerated_publication(VideoStandard::Pal, 0.020, speed, interlace);
        }
    }
}

#[test]
fn ntsc_acceleration_publishes_the_latest_complete_picture_at_each_opportunity() {
    for speed in [2, 4] {
        for interlace in [false, true] {
            accelerated_publication(VideoStandard::Ntsc, 1.0 / 60.0, speed, interlace);
        }
    }
}

#[test]
fn pal_acceleration_keeps_the_previous_picture_until_an_interlaced_pair_finishes() {
    let (mut owner, video, initial) = start_accelerated_playback(VideoStandard::Pal, 2, true);
    let mut displayed = initial;
    let mut next_ms = 0;
    let mut previous_field = initial.field_number;
    let mut next_odd = initial.field_odd;

    for (deadline_ms, field_offset, should_publish) in
        [(20, 2, true), (40, 3, false), (60, 4, true)]
    {
        let target = initial.field_number + field_offset;
        let (completed, odd) = loop {
            assert!(
                next_ms < deadline_ms,
                "field {target} missed the test deadline"
            );
            owner.advance(f64::from(next_ms) / 1000.0, || 0.0);
            next_ms += 1;
            let status = owner.status();
            assert!(status.running);
            assert!(!owner.publish(&video).unwrap());
            assert_eq!(
                video.try_consume(initial.generation, |_, _| ()).unwrap(),
                VideoRead::Pending
            );
            assert_eq!(owner.status().publication, displayed.publication);
            if status.field_number != previous_field {
                assert_eq!(status.field_number, previous_field + 1);
                previous_field = status.field_number;
                let odd = completed_interlaced_field_odd(&mut owner, status);
                assert_eq!(odd, next_odd, "field {}", status.field_number);
                next_odd = !odd;
                if previous_field == target {
                    break (status, odd);
                }
            }
        };

        // Delay the next wake until the presentation deadline. The owner
        // advances one slice after the observed completion.
        owner.advance(f64::from(deadline_ms) / 1000.0, || 0.0);
        next_ms = deadline_ms + 1;
        let status = owner.status();
        assert_eq!(status.field_number, completed.field_number);
        assert!(status.cck > completed.cck && status.running);
        assert_eq!(owner.publish(&video).unwrap(), should_publish);
        let picture = video
            .try_consume(initial.generation, |info, _| info)
            .unwrap();
        if should_publish {
            let VideoRead::Frame(info) = picture else {
                panic!("expected a complete pair at {deadline_ms} ms, received {picture:?}");
            };
            assert_eq!(info.field_number, completed.field_number);
            assert_eq!(info.cck, completed.cck);
            assert!(info.interlaced && info.complete);
            assert_eq!(info.field_odd, odd);
            assert_eq!(info.publication, displayed.publication + 1);
            displayed = info;
        } else {
            assert!(displayed.complete);
            assert_eq!(completed.field_number, displayed.field_number + 1);
            assert_eq!(picture, VideoRead::Pending);
        }
        assert_eq!(owner.status().publication, displayed.publication);
    }
}

#[test]
fn the_next_interlaced_publication_contains_the_new_pair_after_skipped_fields() {
    let (mut owner, video, initial) = start_accelerated_playback(VideoStandard::Pal, 2, true);
    let mut previous = initial.field_number;
    let mut released_at = None;
    for tick in 0..=600 {
        owner.advance(f64::from(tick) * 0.001, || 0.0);
        let status = owner.status();
        if previous != status.field_number {
            assert_eq!(status.field_number, previous + 1);
            previous = status.field_number;
            // Each following field receives its own literal COLOR00 blue level.
            assert!(owner.machine.memory_bus().write_custom_word(
                config::custom_reg::denise::REGISTER_COLOR00,
                ((previous + 1) & 15) as u16,
                "CPU"
            ));
        }
        let published = owner.publish(&video).unwrap();
        if released_at.is_none() && previous >= initial.field_number + 12 {
            assert_eq!(owner.status().publication, initial.publication + 2);
            for _ in 0..2 {
                let VideoRead::Frame(old) = video
                    .try_consume(initial.generation, |info, _| info)
                    .unwrap()
                else {
                    panic!("Missing earlier interlaced picture");
                };
                assert!(old.field_number < previous);
            }
            released_at = Some(previous);
        } else if let Some(released) = released_at {
            if published {
                let VideoRead::Frame(()) = video
                    .try_consume(initial.generation, |info, pixels| {
                        assert!(info.interlaced && info.complete);
                        assert!(info.field_number > released);
                        let last_row = 80 + usize::from(info.field_odd);
                        let prior_row = 80 + usize::from(!info.field_odd);
                        let blue = |field: u64| 0xff00_0000 | ((field as u32 & 15) * 17);
                        assert_eq!(
                            pixels[last_row * info.row_stride + 80],
                            blue(info.field_number)
                        );
                        assert_eq!(
                            pixels[prior_row * info.row_stride + 80],
                            blue(info.field_number - 1)
                        );
                    })
                    .unwrap()
                else {
                    panic!("Missing newly selected field pair");
                };
                return;
            }
        }
    }
    panic!("No eligible field pair after releasing both buffers");
}

impl MachineOwner {
    pub(crate) fn set_test_background_color(&mut self, rgb: u16) {
        assert!(self.machine.memory_bus().write_custom_word(
            config::custom_reg::denise::REGISTER_COLOR00,
            rgb,
            "CPU"
        ));
    }

    pub(crate) fn new_video_exchange() -> VideoExchange {
        VideoExchange::new(vec![0; FRAME_BUFFER_CAPACITY])
    }

    pub(crate) fn read_audio_samples(
        &mut self,
        destination: &mut [machine_loop::paula::audio::StereoSample],
    ) -> usize {
        if self.gameplay_enabled() {
            self.machine.read_audio_samples(destination)
        } else {
            0
        }
    }
}

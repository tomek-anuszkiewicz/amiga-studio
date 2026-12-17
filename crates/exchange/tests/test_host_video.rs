#![allow(clippy::unwrap_used, clippy::panic)]

#[path = "../src/shared/video.rs"]
pub mod video;
use machine_loop::denise::frame_builder::FRAME_BUFFER_CAPACITY;
use video::{FrameInfo, PictureChoice, VideoExchange, VideoExchangeError};

#[path = "support/video_read.rs"]
mod video_read;
use video_read::{InspectPicture, VideoRead};

use std::sync::Arc;
use std::sync::Barrier;
use std::time::{Duration, Instant};

fn info(publication: u64) -> FrameInfo {
    FrameInfo {
        width: 4,
        height: 2,
        row_stride: 6,
        field_number: publication / 2,
        publication,
        cck: publication * 100,
        generation: 1,
        #[cfg(not(target_arch = "wasm32"))]
        view_epoch: 0,
        request_id: None,
        interlaced: true,
        field_odd: publication % 2 != 0,
        complete: publication % 3 != 0,
    }
}

fn stage(exchange: &VideoExchange, metadata: FrameInfo) -> bool {
    exchange
        .try_stage(metadata, 0, |pixels, _| {
            Arc::get_mut(pixels)
                .unwrap()
                .fill(metadata.publication as u32);
            true
        })
        .unwrap()
}

fn select(exchange: &VideoExchange, metadata: FrameInfo) {
    while exchange
        .try_present(metadata.generation, 0, metadata.publication)
        .unwrap()
        .is_none()
    {
        std::thread::yield_now();
    }
}

#[test]
fn picture_lock_contention_retries_while_owned_allocations_wait_for_release() {
    let exchange = VideoExchange::new(vec![0; 12]);
    assert!(stage(&exchange, info(1)));
    select(&exchange, info(1));
    let (a, _) = exchange
        .take(
            |_| {
                assert!(!exchange.can_stage().unwrap());
                PictureChoice::Accept
            },
            false,
            || {},
        )
        .unwrap();
    assert!(exchange.take_writer_contention());
    assert!(!exchange.take_writer_contention());
    assert!(stage(&exchange, info(2)));
    select(&exchange, info(2));
    assert!(!exchange.can_stage().unwrap());
    assert!(!exchange.take_writer_contention());
    drop(a);
    assert!(exchange.can_stage().unwrap());
}

#[test]
fn an_active_reader_and_an_unread_picture_reserve_both_slots() {
    let exchange = Arc::new(VideoExchange::new(vec![0; 12]));
    let barrier = Arc::new(Barrier::new(2));
    assert!(exchange
        .try_stage(info(1), 0, |pixels, _| {
            assert_eq!(
                exchange.try_consume(1, |_, _| ()).unwrap(),
                VideoRead::Pending
            );
            assert!(!stage(&exchange, info(2)));
            Arc::get_mut(pixels).unwrap().fill(1);
            true
        })
        .unwrap());
    select(&exchange, info(1));
    let reader = {
        let exchange = exchange.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            assert_eq!(
                exchange
                    .try_consume(1, |metadata, pixels| {
                        assert_eq!(metadata, info(1));
                        assert_eq!(pixels, &[1; 12]);
                        barrier.wait();
                        barrier.wait();
                        assert_eq!(pixels, &[1; 12]);
                    })
                    .unwrap(),
                VideoRead::Frame(())
            );
        })
    };
    barrier.wait();
    assert!(stage(&exchange, info(2)));
    select(&exchange, info(2));
    for id in 3..=5 {
        assert!(!exchange.can_stage().unwrap());
        assert!(!stage(&exchange, info(id)));
    }
    barrier.wait();
    reader.join().unwrap();
    assert_eq!(
        exchange
            .try_consume(1, |metadata, pixels| {
                assert_eq!(pixels, &[2; 12]);
                metadata
            })
            .unwrap(),
        VideoRead::Frame(info(2))
    );
    assert_eq!(exchange.try_present(1, 0, 6).unwrap(), Some(false));
    assert!(stage(&exchange, info(6)));
    select(&exchange, info(6));
    let frame = exchange
        .take(|_| PictureChoice::Accept, true, || {})
        .unwrap()
        .0
        .unwrap();
    assert_eq!(frame.info, info(6));
    assert_eq!(frame.pixels(), &[6; 12]);
}

#[test]
fn invalid_bounds_do_not_publish_and_stale_images_release_the_buffer() {
    let exchange = VideoExchange::new(vec![0; 12]);
    for (width, height, row_stride) in [
        (0, 2, 6),
        (4, 0, 6),
        (7, 2, 6),
        (4, 3, 6),
        (1, usize::MAX, 2),
    ] {
        let invalid = FrameInfo {
            width,
            height,
            row_stride,
            ..info(1)
        };
        assert_eq!(
            exchange.try_stage(invalid, 0, |_, _| panic!(
                "Invalid geometry reached the writer"
            )),
            Err(VideoExchangeError::InvalidFrame)
        );
        assert_eq!(
            exchange.try_consume(1, |_, _| ()).unwrap(),
            VideoRead::Pending
        );
    }
    assert_eq!(
        exchange.try_stage(info(1), 0, |_, _| false),
        Err(VideoExchangeError::InvalidFrame)
    );
    assert!(stage(&exchange, info(1)));
    assert_eq!(exchange.try_present(1, 2, 1).unwrap(), Some(false));
    assert!(stage(&exchange, info(1)));
    select(&exchange, info(1));
    assert_eq!(
        exchange
            .try_consume(2, |_, _| -> () { panic!("Stale frame reached the reader") })
            .unwrap(),
        VideoRead::Discarded
    );
    let current = FrameInfo {
        generation: 2,
        ..info(7)
    };
    assert!(stage(&exchange, current));
    select(&exchange, current);
    assert_eq!(
        exchange.try_consume(2, |metadata, _| metadata).unwrap(),
        VideoRead::Frame(current)
    );
}

#[test]
fn the_receiver_selects_the_latest_eligible_picture_and_retains_a_future_generation() {
    let exchange = VideoExchange::new(vec![0; 12]);
    let first = info(1);
    let future = FrameInfo {
        generation: 2,
        ..info(2)
    };
    for metadata in [first, future] {
        assert!(stage(&exchange, metadata));
        select(&exchange, metadata);
    }
    let (frame, released) = exchange
        .take(
            |meta| {
                if meta.generation == 1 {
                    PictureChoice::Accept
                } else {
                    PictureChoice::Wait
                }
            },
            true,
            || {},
        )
        .unwrap();
    assert!(!released);
    assert_eq!(frame.unwrap().pixels(), &[1; 12]);
    assert!(exchange.try_invalidate().unwrap());
    for id in [3] {
        let next = FrameInfo {
            generation: 2,
            ..info(id)
        };
        assert!(stage(&exchange, next));
        select(&exchange, next);
    }
    let (newest, released) = exchange
        .take(|_| PictureChoice::Accept, true, || {})
        .unwrap();
    assert!(released);
    assert_eq!(newest.unwrap().pixels(), &[3; 12]);
}

#[test]
fn concurrent_exchange_keeps_metadata_pixels_and_publication_order_coherent() {
    let exchange = Arc::new(VideoExchange::new(vec![0; 12]));
    let producer_exchange = exchange.clone();
    let deadline = Instant::now() + Duration::from_secs(10);
    let producer = std::thread::spawn(move || {
        for publication in 1..=1000 {
            while !stage(&producer_exchange, info(publication)) {
                assert!(Instant::now() < deadline, "Producer did not make progress");
                std::thread::yield_now();
            }
            select(&producer_exchange, info(publication));
        }
    });
    let mut last = 0;
    while last < 1000 {
        assert!(
            Instant::now() < deadline,
            "Consumer did not receive the last picture"
        );
        if let VideoRead::Frame(publication) = exchange
            .try_consume(1, |metadata, pixels| {
                let publication = metadata.publication;
                assert_eq!(metadata, info(publication));
                assert_eq!(pixels, &[publication as u32; 12]);
                std::thread::yield_now();
                assert_eq!(pixels, &[publication as u32; 12]);
                publication
            })
            .unwrap()
        {
            assert!(publication > last);
            last = publication;
        }
        std::thread::yield_now();
    }
    producer.join().unwrap();
}

#[test]
fn the_machine_and_two_picture_slots_rotate_exactly_three_raster_allocations() {
    let mut machine = debugger::DebuggerSession::new();
    let frame = &mut machine.machine.memory_bus.denise.frame_builder;
    let exchange = VideoExchange::new(vec![0; FRAME_BUFFER_CAPACITY]);
    let mut allocations = std::collections::BTreeSet::new();
    for sequence in 1..=12 {
        frame.write_pixel_pair(0, 0, [sequence as u32; 2]);
        frame.resolve_pixels();
        let geometry = FrameInfo {
            width: frame.width as usize,
            height: frame.height as usize,
            row_stride: frame.row_stride(),
            ..info(sequence)
        };
        assert!(exchange
            .try_stage(geometry, 0, |spare, matched| frame
                .exchange_buffer(spare, matched))
            .unwrap());
        select(&exchange, geometry);
        let (ready, _) = exchange
            .take(|_| PictureChoice::Accept, false, || {})
            .unwrap();
        let ready = ready.unwrap();
        assert_eq!(ready.pixels()[0], sequence as u32);
        allocations.insert(ready.pixels().as_ptr());
    }
    assert_eq!(allocations.len(), 3);
}

#[test]
fn real_frame_builder_handoff_leaves_published_pixels_and_drawing_independent() {
    for (standard, height) in [
        (config::VideoStandard::Pal, 568),
        (config::VideoStandard::Ntsc, 480),
    ] {
        let mut session = debugger::DebuggerSession::new();
        let frame = &mut session.machine.memory_bus.denise.frame_builder;
        frame.set_video_standard(standard);
        let exchange = VideoExchange::new(vec![0; FRAME_BUFFER_CAPACITY]);
        frame.set_field_mode(true, false);
        frame.write_pixel_pair(0, 0, [0xffff_0000; 2]);
        frame.write_pixel_pair(718, height - 2, [0xff11_2233; 2]);
        frame.finish_field(height / 2);
        let metadata = FrameInfo {
            width: frame.width as usize,
            height: frame.height as usize,
            row_stride: frame.row_stride(),
            field_number: frame.frame_number,
            ..info(1)
        };
        assert!(exchange
            .try_stage(metadata, 0, |pixels, matches| frame
                .exchange_buffer(pixels, matches))
            .unwrap());
        select(&exchange, metadata);
        frame.set_field_mode(true, true);
        frame.write_pixel_pair(0, 1, [0xff00_00ff; 2]);
        assert_eq!(
            exchange
                .try_consume(1, |received, pixels| {
                    assert_eq!(received, metadata);
                    assert_eq!(
                        [received.width, received.height, received.row_stride],
                        [720, height, 720]
                    );
                    assert_eq!(pixels[720 * height - 721], 0xff11_2233);
                    assert_eq!(pixels.len(), 720 * height);
                    assert_eq!(pixels[0], 0xffff_0000);
                    assert_eq!(pixels[720], 0xff00_0000);
                })
                .unwrap(),
            VideoRead::Frame(())
        );
        assert_eq!(frame.get_pixel(0, 0), 0xffff_0000);
        assert_eq!(frame.get_pixel(0, 1), 0xff00_00ff);
    }
}

#[test]
fn a_batch_ending_between_fields_selects_only_its_newest_complete_picture() {
    let exchange = VideoExchange::new(vec![0; 12]);
    assert_eq!(exchange.try_present(1, 0, 1).unwrap(), Some(false));
    for last_field in [2, 4] {
        let pair = FrameInfo {
            field_number: last_field,
            ..info(last_field)
        };
        assert!(stage(&exchange, pair));
        assert_eq!(
            exchange.try_consume(1, |_, _| ()).unwrap(),
            VideoRead::Pending
        );
    }
    // Field 5 is still unpaired. Only 3+4 is available at this deadline.
    assert_eq!(exchange.try_present(1, 0, 1).unwrap(), Some(true));
    assert_eq!(
        exchange
            .try_consume(1, |info, pixels| (
                info.field_number,
                info.publication,
                pixels[0]
            ))
            .unwrap(),
        VideoRead::Frame((4, 1, 4))
    );
    assert_eq!(exchange.try_present(1, 0, 2).unwrap(), Some(false));
    assert_eq!(
        exchange.try_consume(1, |_, _| ()).unwrap(),
        VideoRead::Pending
    );
    assert!(stage(
        &exchange,
        FrameInfo {
            field_number: 6,
            ..info(6)
        }
    ));
    assert_eq!(exchange.try_present(1, 0, 2).unwrap(), Some(true));
    assert_eq!(
        exchange
            .try_consume(1, |info, pixels| (
                info.field_number,
                info.publication,
                pixels[0]
            ))
            .unwrap(),
        VideoRead::Frame((6, 2, 6))
    );
}

#[test]
fn repeated_parity_restarts_a_pair_and_fields_cannot_cross_a_layout_or_gap() {
    use video::InterlacedPair;
    for odd in [false, true] {
        let mut pair = InterlacedPair::default();
        assert!(!pair.finish(1, 7, odd));
        assert!(!pair.finish(2, 7, odd));
        assert!(pair.finish(3, 7, !odd));
        assert!(!pair.finish(4, 7, odd));
        assert!(!pair.finish(5, 8, !odd));
        assert!(!pair.finish(7, 8, odd));
        assert!(pair.finish(8, 8, !odd));
        assert!(!pair.finish(9, 8, odd));
        assert!(pair.finish(10, 8, !odd));
    }
}

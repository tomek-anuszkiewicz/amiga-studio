#[path = "../benches/bench_denise/bench_denise_frame_buffer.rs"]
mod bench_denise_frame_buffer;
#[path = "../benches/bench_denise/bench_denise_rendering.rs"]
mod bench_denise_rendering;
#[path = "../benches/bench_denise/bench_denise_work.rs"]
mod bench_denise_work;

use denise::frame_builder::allocate_exchange_buffer;

#[test]
fn receiver_benchmark_batches_produce_the_expected_raster_and_work() {
    for case in bench_denise_rendering::Case::ALL {
        let mut trial = case.prepare();
        let identity = (case.id(), case.fixture_id());
        trial
            .run()
            .unwrap_or_else(|error| panic!("{identity:?}: {error}"));
        let observed = trial
            .verify()
            .unwrap_or_else(|error| panic!("{identity:?}: {error}"));
        assert_eq!(observed, case.expected_work(), "{identity:?}");
    }
}

#[test]
fn framebuffer_benchmark_batches_produce_the_expected_rows_and_field() {
    for case in bench_denise_frame_buffer::Case::ALL {
        let mut trial = case.prepare();
        let mut spare = case.spare_pixels().map(allocate_exchange_buffer);
        let identity = (case.id(), case.fixture_id());
        trial
            .run(|frame| {
                spare
                    .as_mut()
                    .is_some_and(|spare| frame.exchange_buffer(spare, false))
            })
            .unwrap_or_else(|error| panic!("{identity:?}: {error}"));
        let observed = trial
            .verify(spare.as_deref().map(Box::as_ref))
            .unwrap_or_else(|error| panic!("{identity:?}: {error}"));
        assert_eq!(observed, case.expected_work(), "{identity:?}");
    }
}

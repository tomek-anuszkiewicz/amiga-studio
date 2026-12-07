use denise::frame_builder::allocate_exchange_buffer;

use super::bench_denise_frame_buffer;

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

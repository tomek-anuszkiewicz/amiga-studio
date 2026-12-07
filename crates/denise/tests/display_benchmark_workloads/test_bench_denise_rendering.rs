use super::bench_denise_rendering;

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

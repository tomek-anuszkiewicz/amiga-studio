#[allow(
    dead_code,
    reason = "This test target exercises the collector without file I/O"
)]
#[path = "../../benchmark_support/component_benchmark_trace.rs"]
mod component_benchmark_trace;

use component_benchmark_trace::{collect, Trace};
use std::time::Duration;

#[test]
fn warmup_and_crossing_batch_complete_before_the_trace_is_returned() {
    let boundaries = [0, 100, 260, 360, 2765, 2770];
    let mut times = boundaries.map(Duration::from_millis).into_iter();
    let mut executions = [(1, 2), (2, 2), (60_000_000, 10), (30_000_000, 10)].into_iter();

    let result = collect(
        || times.next().unwrap_or_default(),
        || {
            executions
                .next()
                .ok_or_else(|| "unexpected batch".to_owned())
        },
    )
    .map(|trace| (trace, times.next()));

    assert_eq!(
        result,
        Ok((
            Trace {
                warmup_ns: 260_000_000,
                batches: vec![
                    [100_000_000, 60_000_000, 10],
                    [2_505_000_000, 30_000_000, 10]
                ],
            },
            Some(Duration::from_millis(2770)),
        ))
    );
}

#[test]
fn an_incorrect_batch_after_valid_work_invalidates_the_observation() {
    let mut times = [0, 250, 750, 2800].map(Duration::from_millis).into_iter();
    let mut executions = [
        Ok((1, 2)),
        Ok((30_000_000, 10)),
        Err("changed guest output".to_owned()),
    ]
    .into_iter();

    assert_eq!(
        collect(
            || times.next().unwrap_or_default(),
            || executions
                .next()
                .unwrap_or_else(|| Err("unexpected batch".to_owned())),
        ),
        Err("changed guest output".to_owned())
    );
    assert_eq!(times.next(), Some(Duration::from_millis(2800)));
}

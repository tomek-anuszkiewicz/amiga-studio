#![allow(clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/shared/host_input.rs"]
pub mod host_input;
#[allow(dead_code)]
#[path = "../src/worker/input.rs"]
mod input;
#[allow(dead_code)]
#[path = "../src/worker/playback.rs"]
mod playback;

use config::VideoStandard;
use playback::Playback;

#[test]
fn presentation_clock_takes_each_deadline_once_and_skips_expired_opportunities() {
    let start = 0.25;
    let before_boundary = 0.000_001;
    for (standard, [first, second, late, next]) in [
        (VideoStandard::Pal, [0.020, 0.040, 0.120, 0.140]),
        (
            VideoStandard::Ntsc,
            [1.0 / 60.0, 2.0 / 60.0, 6.0 / 60.0, 7.0 / 60.0],
        ),
    ] {
        let mut playback = Playback::default();
        for (elapsed, due) in [
            (0.0, false),
            (first - before_boundary, false),
            (first, true),
            (first, false),
            (second, true),
            (late, true),
            (late, false),
            (next - before_boundary, false),
            (next, true),
        ] {
            assert_eq!(
                playback.presentation_due(start + elapsed, standard),
                due,
                "{standard:?} at {elapsed} s"
            );
        }
    }
}

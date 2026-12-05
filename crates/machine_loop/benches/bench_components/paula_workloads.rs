//! Standalone workloads for Paula's audio and disk engines.

mod audio;
mod disk;
mod interrupts;

use super::measurement::{Options, Report};

pub const CASES: &[&str] = &[
    "PAU-01-active",
    "PAU-01-quiet",
    "PAU-02-filter-off",
    "PAU-02-filter-on",
    "PAU-03-read-empty",
    "PAU-03-read-queued",
    "PAU-03-write",
    "PAU-04-stable",
    "PAU-04-changing",
];

pub fn run(case: &str, options: &Options) -> Result<Report, String> {
    match case {
        "PAU-01-active" => audio::dma(options, true),
        "PAU-01-quiet" => audio::dma(options, false),
        "PAU-02-filter-off" => audio::pcm(options, false),
        "PAU-02-filter-on" => audio::pcm(options, true),
        "PAU-03-read-empty" => disk::read(options, false),
        "PAU-03-read-queued" => disk::read(options, true),
        "PAU-03-write" => disk::write(options),
        "PAU-04-stable" => interrupts::run(options, false),
        "PAU-04-changing" => interrupts::run(options, true),
        _ => Err(format!("unknown Paula workload: {case}")),
    }
}

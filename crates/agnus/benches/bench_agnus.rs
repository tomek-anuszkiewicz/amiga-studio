//! Standalone optimized measurements of granted Copper and Blitter work.

#[path = "bench_agnus/bench_agnus_workloads.rs"]
mod bench_agnus_workloads;
#[path = "../../benchmark_support/component_benchmark_trace.rs"]
mod component_benchmark_trace;

use bench_agnus_workloads::{Case, Fixture, Trial, Work};
use std::hint::black_box;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: cargo bench -p agnus --bench bench_agnus -- \
--case CASE --min-ms MILLISECONDS --series COUNT [--output PATH]\n\
Cases: BLT-01, BLT-02, BLT-03, BLT-04-inclusive, BLT-04-exclusive, BLT-05, BLT-06,\n\
       BLT-07-down-right, BLT-07-up-left, COP-01, all\n\
Without --output, the benchmark writes the report to stdout.\nPeak protocol: --prepare-peak CASE DIRECTORY, then --measure-peak CASE DIRECTORY";
const TIMER_PROBES: usize = 32;

#[derive(Debug)]
struct Config {
    cases: Vec<Case>,
    min_ms: u64,
    series: usize,
    output: Option<PathBuf>,
}

fn parse(mut args: Vec<String>) -> Result<Option<Config>, String> {
    // Cargo adds this marker even to benchmarks with the harness disabled.
    if args.last().is_some_and(|argument| argument == "--bench") {
        args.pop();
    }
    if args.is_empty() || matches!(args.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        return Ok(None);
    }
    let mut cases = None;
    let mut min_ms = None;
    let mut series = None;
    let mut output = None;
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(format!("Missing value for {}", pair[0]));
        };
        match flag.as_str() {
            "--case" if cases.is_none() => {
                cases = Some(if value == "all" {
                    Case::ALL.to_vec()
                } else {
                    vec![Case::ALL
                        .into_iter()
                        .find(|case| case.id() == value)
                        .ok_or_else(|| format!("Unknown case {value}"))?]
                });
            }
            "--min-ms" if min_ms.is_none() => {
                min_ms = value.parse::<u64>().ok().filter(|count| *count > 0);
                if min_ms.is_none() {
                    return Err("--min-ms must be positive".into());
                }
            }
            "--series" if series.is_none() => {
                series = value.parse::<usize>().ok().filter(|count| *count > 0);
                if series.is_none() {
                    return Err("--series must be positive".into());
                }
            }
            "--output" if output.is_none() => output = Some(PathBuf::from(value)),
            _ => return Err(format!("Unknown or repeated option {flag}")),
        }
    }
    Ok(Some(Config {
        cases: cases.ok_or("Set --case")?,
        min_ms: min_ms.ok_or("Set --min-ms")?,
        series: series.ok_or("Set --series")?,
        output,
    }))
}

#[derive(Debug, Default)]
struct Sample {
    elapsed_ns: u128,
    setup_ns: u128,
    validation_ns: u128,
    batches: usize,
    observed: Work,
}

fn sample(fixture: &Fixture, case: Case, minimum: Duration) -> Result<Sample, String> {
    let expected = case.expected_work();
    let allocation = Instant::now();
    let mut trial = fixture.trial();
    let mut result = Sample {
        setup_ns: allocation.elapsed().as_nanos(),
        ..Sample::default()
    };
    loop {
        let (elapsed, setup, validation, observed) = batch(fixture, &mut trial, expected)?;
        result.elapsed_ns += elapsed;
        result.setup_ns += setup;
        result.validation_ns += validation;
        result.batches += 1;
        result.observed += observed;
        if result.elapsed_ns >= minimum.as_nanos() {
            return Ok(result);
        }
    }
}

fn batch(
    fixture: &Fixture,
    trial: &mut Trial,
    expected: Work,
) -> Result<(u128, u128, u128, Work), String> {
    let setup = Instant::now();
    fixture.reset_trial(trial);
    let setup_ns = setup.elapsed().as_nanos();

    let start = Instant::now();
    let observed = black_box(black_box(&mut *trial).run_batch(expected));
    let execution_ns = start.elapsed().as_nanos();

    let validation = Instant::now();
    fixture.validate_trial(trial, observed)?;
    Ok((
        execution_ns,
        setup_ns,
        validation.elapsed().as_nanos(),
        observed,
    ))
}

fn run_peak(request: &component_benchmark_trace::Request) -> Result<(), String> {
    let case = Case::ALL
        .into_iter()
        .find(|case| case.id() == request.case)
        .ok_or_else(|| format!("Unknown case {}", request.case))?;
    let fixture = Fixture::new(case);
    fixture.replay()?;
    let expected = case.expected_work();
    if request.measure {
        let mut trial = fixture.trial();
        component_benchmark_trace::measure(&request.directory, || {
            let (elapsed, _, _, work) = batch(&fixture, &mut trial, expected)?;
            Ok((elapsed, work.units as u64))
        })?;
    }
    request.write_workload(&format!(
        "{{\"case_id\":\"{}\",\"fixture\":{{\"id\":\"{}\"}},\"unit\":\"{}\",\"expected_per_batch\":{}}}",
        case.id(),
        case.fixture_id(),
        case.unit(),
        work_json(expected),
    ))
}

fn work_json(work: Work) -> String {
    format!(
        "{{\"units\":{},\"ccks\":{},\"reads\":{},\"writes\":{},\"moves\":{}}}",
        work.units, work.ccks, work.reads, work.writes, work.moves
    )
}

fn sample_json(sample: &Sample) -> String {
    format!(
        "{{\"elapsed_ns\":{},\"setup_ns\":{},\"validation_ns\":{},\"batches\":{},\"observed\":{}}}",
        sample.elapsed_ns,
        sample.setup_ns,
        sample.validation_ns,
        sample.batches,
        work_json(sample.observed),
    )
}

fn case_report(case: Case, minimum: Duration, series: usize) -> Result<String, String> {
    let fixture = Fixture::new(case);
    let replay_start = Instant::now();
    let replay = fixture.replay()?;
    let replay_elapsed_ns = replay_start.elapsed().as_nanos();
    let warmup = sample(&fixture, case, minimum)?;
    let samples: Vec<String> = (0..series)
        .map(|_| sample(&fixture, case, minimum).map(|result| sample_json(&result)))
        .collect::<Result<_, _>>()?;
    // Case identifiers, labels, and units are fixed ASCII literals.
    Ok(format!(
        "{{\"id\":\"{}\",\"variant\":\"{}\",\"fixture_id\":\"{}\",\"unit\":\"{}\",\
         \"expected_per_batch\":{},\"replay\":{},\"replay_elapsed_ns\":{},\"warmup\":{},\"samples\":[{}]}}",
        case.id(),
        case.variant(),
        case.fixture_id(),
        case.unit(),
        work_json(case.expected_work()),
        work_json(replay),
        replay_elapsed_ns,
        sample_json(&warmup),
        samples.join(",\n"),
    ))
}

fn report(config: &Config) -> Result<String, String> {
    let timer_probe: Vec<_> = (0..TIMER_PROBES)
        .map(|_| {
            let start = Instant::now();
            black_box(());
            start.elapsed().as_nanos()
        })
        .collect();
    let minimum = Duration::from_millis(config.min_ms);
    let cases: Vec<_> = config
        .cases
        .iter()
        .map(|&case| {
            case_report(case, minimum, config.series)
                .map_err(|error| format!("{}: {error}", case.id()))
        })
        .collect::<Result<_, _>>()?;
    Ok(format!(
        "{{\"schema_version\":1,\"protocol\":\"agnus-component-v1\",\"build_profile\":\"bench\",\
         \"min_ms\":{},\"series\":{},\"timer_probe_ns\":{timer_probe:?},\"cases\":[\n{}\n]}}\n",
        config.min_ms,
        config.series,
        cases.join(",\n"),
    ))
}

fn write_report(config: Config, report: &str) -> io::Result<()> {
    match config.output {
        Some(path) => std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(report.as_bytes()),
        None => io::stdout().lock().write_all(report.as_bytes()),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match component_benchmark_trace::Request::parse(&args) {
        Ok(Some(request)) => {
            return match run_peak(&request) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{} failed: {error}", request.case);
                    ExitCode::from(3)
                }
            };
        }
        Ok(None) => {}
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    }
    let config = match parse(args) {
        Ok(Some(config)) => config,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let report = match report(&config) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("Agnus pilot guest work failed: {error}");
            return ExitCode::from(3);
        }
    };
    if let Err(error) = write_report(config, &report) {
        eprintln!("Cannot write the Agnus pilot report: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

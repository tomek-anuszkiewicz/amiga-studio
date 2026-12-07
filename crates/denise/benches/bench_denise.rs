//! Optimized Denise receiver and framebuffer measurements.

#[path = "bench_denise/bench_denise_frame_buffer.rs"]
mod bench_denise_frame_buffer;
#[path = "bench_denise/bench_denise_rendering.rs"]
mod bench_denise_rendering;
#[path = "bench_denise/bench_denise_work.rs"]
mod bench_denise_work;
#[path = "../../benchmark_support/component_benchmark_trace.rs"]
mod component_benchmark_trace;

use bench_denise_work::Work;
use denise::frame_builder::allocate_exchange_buffer;
use std::hint::black_box;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: cargo bench -p denise --bench bench_denise -- \
--case CASE --min-ms MILLISECONDS --series COUNT [--output PATH]\n\
Peak protocol: --prepare-peak CASE DIRECTORY, then --measure-peak CASE DIRECTORY";

#[derive(Clone, Copy)]
enum Case {
    Receiver(bench_denise_rendering::Case),
    FrameBuffer(bench_denise_frame_buffer::Case),
}

impl Case {
    fn all() -> impl Iterator<Item = Self> {
        bench_denise_rendering::Case::ALL
            .into_iter()
            .map(Self::Receiver)
            .chain(
                bench_denise_frame_buffer::Case::ALL
                    .into_iter()
                    .map(Self::FrameBuffer),
            )
    }

    fn id(self) -> &'static str {
        match self {
            Self::Receiver(case) => case.id(),
            Self::FrameBuffer(case) => case.id(),
        }
    }

    fn report(self, mode: Mode<'_>) -> Result<String, String> {
        match self {
            Self::Receiver(case) => measure(
                mode,
                case.id(),
                case.fixture_id(),
                "row",
                case.expected_work(),
                || case.prepare(),
                bench_denise_rendering::Trial::run,
                bench_denise_rendering::Trial::verify,
            ),
            Self::FrameBuffer(case) => measure(
                mode,
                case.id(),
                case.fixture_id(),
                "field",
                case.expected_work(),
                || {
                    (
                        case.prepare(),
                        case.spare_pixels().map(allocate_exchange_buffer),
                    )
                },
                |(trial, spare)| {
                    trial.run(|frame| {
                        spare
                            .as_mut()
                            .is_some_and(|spare| frame.exchange_buffer(spare, false))
                    })
                },
                |(trial, spare)| trial.verify(spare.as_deref().map(Box::as_ref)),
            ),
        }
    }
}

enum Mode<'a> {
    Diagnostic { minimum: Duration, series: usize },
    Peak(&'a component_benchmark_trace::Request),
}

struct Options {
    cases: Vec<Case>,
    min_ms: u64,
    series: usize,
    output: Option<PathBuf>,
}

fn parse(mut args: Vec<String>) -> Result<Option<Options>, String> {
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
                    Case::all().collect()
                } else {
                    vec![Case::all()
                        .find(|case| case.id() == value)
                        .ok_or_else(|| format!("Unknown case {value}"))?]
                });
            }
            "--min-ms" if min_ms.is_none() => {
                min_ms = Some(
                    value
                        .parse::<u64>()
                        .ok()
                        .filter(|count| *count > 0)
                        .ok_or("--min-ms must be positive")?,
                );
            }
            "--series" if series.is_none() => {
                series = Some(
                    value
                        .parse::<usize>()
                        .ok()
                        .filter(|count| *count > 0)
                        .ok_or("--series must be positive")?,
                );
            }
            "--output" if output.is_none() => output = Some(PathBuf::from(value)),
            _ => return Err(format!("Unknown or repeated option {flag}")),
        }
    }
    Ok(Some(Options {
        cases: cases.ok_or("Set --case")?,
        min_ms: min_ms.ok_or("Set --min-ms")?,
        series: series.ok_or("Set --series")?,
        output,
    }))
}

#[derive(Default)]
struct Sample {
    elapsed_ns: u128,
    setup_ns: u128,
    validation_ns: u128,
    batches: usize,
}

struct Measurement<Prepare, Run, Verify> {
    expected: Work,
    prepare: Prepare,
    run: Run,
    verify: Verify,
}

impl<T, Prepare, Run, Verify> Measurement<Prepare, Run, Verify>
where
    Prepare: Fn() -> T,
    Run: Fn(&mut T) -> Result<(), String>,
    Verify: Fn(&T) -> Result<Work, String>,
{
    fn verify_trial(&self, state: &T) -> Result<Work, String> {
        let observed = (self.verify)(state)?;
        if observed != self.expected {
            return Err(format!("expected {:?}, got {observed:?}", self.expected));
        }
        Ok(observed)
    }

    fn batch(&self) -> Result<(u128, u128, u128), String> {
        let setup = Instant::now();
        let mut state = (self.prepare)();
        let setup_ns = setup.elapsed().as_nanos();

        let start = Instant::now();
        let result = black_box((self.run)(black_box(&mut state)));
        let elapsed_ns = start.elapsed().as_nanos();
        result?;

        let validation = Instant::now();
        self.verify_trial(&state)?;
        Ok((elapsed_ns, setup_ns, validation.elapsed().as_nanos()))
    }

    fn sample(&self, minimum: Duration) -> Result<String, String> {
        let mut sample = Sample::default();
        while sample.elapsed_ns < minimum.as_nanos() {
            let (elapsed, setup, validation) = self.batch()?;
            sample.elapsed_ns += elapsed;
            sample.setup_ns += setup;
            sample.validation_ns += validation;
            sample.batches += 1;
        }
        // Every validated batch has exactly the expected counts.
        Ok(format!(
            "{{\"elapsed_ns\":{},\"setup_ns\":{},\"validation_ns\":{},\"batches\":{},\"observed\":{}}}",
            sample.elapsed_ns, sample.setup_ns, sample.validation_ns, sample.batches,
            work_json(&self.expected, sample.batches),
        ))
    }
}

fn measure<T>(
    mode: Mode<'_>,
    id: &str,
    fixture: &str,
    unit: &str,
    expected: Work,
    prepare: impl Fn() -> T,
    run: impl Fn(&mut T) -> Result<(), String>,
    verify: impl Fn(&T) -> Result<Work, String>,
) -> Result<String, String> {
    let measurement = Measurement {
        expected,
        prepare,
        run,
        verify,
    };
    let (minimum, series) = match mode {
        Mode::Peak(request) => {
            let mut replay = (measurement.prepare)();
            (measurement.run)(&mut replay)?;
            measurement.verify_trial(&replay)?;
            drop(replay);
            if request.measure {
                component_benchmark_trace::measure(&request.directory, || {
                    let (elapsed, _, _) = measurement.batch()?;
                    Ok((elapsed, measurement.expected.units as u64))
                })?;
            }
            return Ok(format!(
                "{{\"case_id\":\"{id}\",\"fixture\":{{\"id\":\"{fixture}\"}},\"unit\":\"{unit}\",\
                 \"expected_per_batch\":{}}}",
                work_json(&measurement.expected, 1)
            ));
        }
        Mode::Diagnostic { minimum, series } => (minimum, series),
    };
    let replay_start = Instant::now();
    let mut replay_state = (measurement.prepare)();
    (measurement.run)(&mut replay_state)?;
    let replay = measurement.verify_trial(&replay_state)?;
    let replay_elapsed_ns = replay_start.elapsed().as_nanos();
    drop(replay_state);
    let warmup = measurement.sample(minimum)?;
    let samples: Vec<_> = (0..series)
        .map(|_| measurement.sample(minimum))
        .collect::<Result<_, _>>()?;
    Ok(format!(
        "{{\"id\":\"{id}\",\"variant\":\"{id}\",\"fixture_id\":\"{fixture}\",\"unit\":\"{unit}\",\
         \"expected_per_batch\":{},\"replay\":{},\"replay_elapsed_ns\":{replay_elapsed_ns},\
         \"warmup\":{warmup},\"samples\":[{}]}}",
        work_json(&measurement.expected, 1),
        work_json(&replay, 1),
        samples.join(",\n"),
    ))
}

fn work_json(work: &Work, batches: usize) -> String {
    format!(
        concat!(
            "{{\"units\":{},\"lines\":{},\"ccks\":{},\"bitplane_words\":{},",
            "\"active_channels\":{},\"output_samples\":{},\"stored_samples\":{},",
            "\"cleared_samples\":{},\"fields\":{},\"buffer_exchanges\":{}}}"
        ),
        work.units * batches,
        work.lines * batches,
        work.ccks * batches,
        work.bitplane_words * batches,
        work.active_channels * batches,
        work.output_samples * batches,
        work.stored_samples * batches,
        work.cleared_samples * batches,
        work.fields * batches,
        work.buffer_exchanges * batches,
    )
}

fn report(options: &Options) -> Result<String, String> {
    let probes: Vec<_> = (0..32)
        .map(|_| {
            let start = Instant::now();
            black_box(());
            start.elapsed().as_nanos()
        })
        .collect();
    let cases: Vec<_> = options
        .cases
        .iter()
        .map(|case| {
            case.report(Mode::Diagnostic {
                minimum: Duration::from_millis(options.min_ms),
                series: options.series,
            })
            .map_err(|error| format!("{}: {error}", case.id()))
        })
        .collect::<Result<_, _>>()?;
    Ok(format!(
        "{{\"schema_version\":1,\"protocol\":\"denise-component-v1\",\"build_profile\":\"bench\",\
         \"min_ms\":{},\"series\":{},\"timer_probe_ns\":{probes:?},\"cases\":[\n{}\n]}}\n",
        options.min_ms,
        options.series,
        cases.join(",\n"),
    ))
}

fn write_report(output: Option<PathBuf>, report: &str) -> io::Result<()> {
    match output {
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
            let result = Case::all()
                .find(|case| case.id() == request.case)
                .ok_or_else(|| format!("Unknown case {}", request.case))
                .and_then(|case| case.report(Mode::Peak(&request)))
                .and_then(|workload| request.write_workload(&workload));
            return match result {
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
    let options = match parse(args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            println!(
                "Cases: all, {}",
                Case::all().map(Case::id).collect::<Vec<_>>().join(", ")
            );
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match report(&options) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("Denise and framebuffer guest work failed: {error}");
            return ExitCode::from(3);
        }
    };
    if let Err(error) = write_report(options.output, &result) {
        eprintln!("Cannot write the Denise benchmark report: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

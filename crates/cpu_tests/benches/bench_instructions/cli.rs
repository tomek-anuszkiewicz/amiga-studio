//! Cargo entry point for M68000 instruction benchmarks.

#[path = "../../../benchmark_support/component_benchmark_trace.rs"]
mod component_benchmark_trace;
mod inventory;
mod platform;
mod runner;

fn benchmarks_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.agent/tmp/benchmarks")
}

pub const USAGE: &str = "M68000 Instruction Benchmarks
Usage: cargo bench -p cpu_tests --bench bench_instructions -- COMMAND

Options:
  --inventory                       Write the decoder opcode inventory
  --measure-case CASE DURATION_MS SERIES REPORT_PATH
                                    Measure one assembly case for the catalog workflow
  --measure-workload cpu/rle_roundtrip DURATION_MS SERIES REPORT_PATH
                                    Measure and verify one RLE block round trip
  --prepare-peak cpu/rle_roundtrip DIRECTORY
                                    Validate and retain the guest image
  --measure-peak cpu/rle_roundtrip DIRECTORY
                                    Run the peak measurement with the retained image
  --help, -h                        Print these instructions

Run without options to print these instructions.
Select one command. Unknown or repeated options are errors.";

#[derive(Debug)]
pub enum Command {
    Help,
    Inventory,
    MeasureCase(String, u64, usize, std::path::PathBuf),
    MeasureRoundTrip(u64, usize, std::path::PathBuf),
    Peak(component_benchmark_trace::Request),
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    // Cargo appends its benchmark marker even when the target disables the harness.
    let args = if args.last().is_some_and(|arg| arg == "--bench") {
        &args[..args.len() - 1]
    } else {
        args
    };
    if let Some(request) = component_benchmark_trace::Request::parse(args)? {
        if request.case != runner::ROUND_TRIP_CASE_ID {
            return Err(format!(
                "CPU workload case must be {}",
                runner::ROUND_TRIP_CASE_ID
            ));
        }
        return Ok(Command::Peak(request));
    }
    if args.is_empty() {
        return Ok(Command::Help);
    }
    if let [option, case, duration, series, path] = args {
        let duration = duration
            .parse::<u64>()
            .map_err(|_| "duration must be positive")?;
        let series = series
            .parse::<usize>()
            .map_err(|_| "series must be positive")?;
        if duration == 0 || series == 0 {
            return Err("duration and series must be positive".to_owned());
        }
        return match option.as_str() {
            "--measure-case" => Ok(Command::MeasureCase(
                case.clone(),
                duration,
                series,
                path.into(),
            )),
            "--measure-workload" if case == runner::ROUND_TRIP_CASE_ID => {
                Ok(Command::MeasureRoundTrip(duration, series, path.into()))
            }
            "--measure-workload" => Err(format!(
                "CPU workload case must be {}",
                runner::ROUND_TRIP_CASE_ID
            )),
            _ => Err("Select one benchmark command".to_owned()),
        };
    }
    let [option] = args else {
        return Err("Select one benchmark command".to_owned());
    };
    match option.as_str() {
        "--help" | "-h" => return Ok(Command::Help),
        "--inventory" => return Ok(Command::Inventory),
        _ => Err(format!("Unknown option: {option}")),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse(&args) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("Error: {error}\nUse '--help' for benchmark instructions.");
            std::process::exit(2);
        }
    };
    match command {
        Command::MeasureCase(case_id, duration, series, report_path) => {
            if let Err(error) = runner::measure(&case_id, duration, series, &report_path) {
                eprintln!("ASM benchmark failed: {error}");
                std::process::exit(1);
            }
        }
        Command::MeasureRoundTrip(duration, series, report_path) => {
            check_round_trip(runner::measure_roundtrip(duration, series, &report_path));
        }
        Command::Peak(request) => check_round_trip(runner::peak_roundtrip(&request)),
        Command::Help => println!("{USAGE}"),
        Command::Inventory => {
            let out_dir = benchmarks_dir().join("inventory");
            match inventory::write_decoder_inventory(&out_dir) {
                Ok(counts) => println!(
                    "Decoder inventory: {} legal encodings, {} decode exceptions, {} structural groups. CSV: {}",
                    counts.legal_encodings,
                    counts.decode_exceptions,
                    counts.structural_groups,
                    out_dir.join("decoder_inventory.csv").display()
                ),
                Err(error) => {
                    eprintln!("Inventory failed: {error}");
                    std::process::exit(1);
                }
            }
        }
    }
}

fn check_round_trip(result: Result<(), runner::RoundTripError>) {
    match result {
        Ok(()) => {}
        Err(runner::RoundTripError::Setup(error)) => {
            eprintln!("CPU workload unavailable: {error}");
            std::process::exit(1);
        }
        Err(runner::RoundTripError::GuestWork(error)) => {
            eprintln!("CPU workload guest work failed: {error}");
            std::process::exit(3);
        }
    }
}

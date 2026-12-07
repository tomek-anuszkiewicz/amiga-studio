//! Optimized native measurements of verified component workloads.

mod agnus_workloads;
mod cia_memory_workloads;
mod input_workloads;
mod measurement;
mod paula_workloads;

use measurement::{component_benchmark_trace, Options, Report};
use serde_json::json;
use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

type RunCase = fn(&str, &Options) -> Result<Report, String>;
const WORKLOADS: &[(&[&str], RunCase)] = &[
    (agnus_workloads::CASES, agnus_workloads::run),
    (cia_memory_workloads::CASES, cia_memory_workloads::run),
    (input_workloads::CASES, input_workloads::run),
    (paula_workloads::CASES, paula_workloads::run),
];

struct Diagnostic {
    case: String,
    min_ms: u64,
    series: usize,
    output: PathBuf,
}

fn parse(mut args: Vec<String>) -> Result<Option<Diagnostic>, String> {
    if args.last().is_some_and(|argument| argument == "--bench") {
        args.pop();
    }
    if args.is_empty() || matches!(args.as_slice(), [flag] if flag == "-h" || flag == "--help") {
        return Ok(None);
    }
    let [case_flag, case, duration_flag, duration, series_flag, series, output_flag, output] =
        args.as_slice()
    else {
        return Err(
            "Expected --case CASE --min-ms MILLISECONDS --series COUNT --output PATH".into(),
        );
    };
    if case_flag != "--case"
        || duration_flag != "--min-ms"
        || series_flag != "--series"
        || output_flag != "--output"
    {
        return Err(
            "Expected --case CASE --min-ms MILLISECONDS --series COUNT --output PATH".into(),
        );
    }
    let min_ms = duration
        .parse()
        .ok()
        .filter(|&value| value > 0)
        .ok_or("--min-ms must be positive")?;
    let series = series
        .parse()
        .ok()
        .filter(|&value| value > 0)
        .ok_or("--series must be positive")?;
    Ok(Some(Diagnostic {
        case: case.clone(),
        min_ms,
        series,
        output: PathBuf::from(output),
    }))
}

fn run_case(case: &str, options: &Options) -> Result<Report, String> {
    let (_, run) = WORKLOADS
        .iter()
        .find(|(cases, _)| cases.contains(&case))
        .ok_or_else(|| format!("Unknown case {case}"))?;
    run(case, options)
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    match component_benchmark_trace::Request::parse(&args) {
        Ok(Some(request)) => {
            let case = request.case.clone();
            return match run_case(&case, &Options::Peak(request)) {
                Ok(_) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{case} failed: {error}");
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
    let Diagnostic {
        case,
        min_ms,
        series,
        output,
    } = match parse(args) {
        Ok(Some(request)) => request,
        Ok(None) => {
            println!("Usage: bench_components --case CASE --min-ms MILLISECONDS --series COUNT --output PATH");
            println!(
                "Peak protocol: --prepare-peak CASE DIRECTORY, then --measure-peak CASE DIRECTORY"
            );
            for (cases, _) in WORKLOADS {
                println!("{}", cases.join(", "));
            }
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if !WORKLOADS
        .iter()
        .any(|(cases, _)| cases.contains(&case.as_str()))
    {
        eprintln!("Unknown case {case}");
        return ExitCode::from(2);
    }
    let report = match run_case(&case, &Options::Diagnostic { min_ms, series }) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{case} failed guest verification: {error}");
            return ExitCode::from(3);
        }
    };
    let bytes = json!({
        "schema_version": 1,
        "protocol": "component-workload-v1",
        "min_ms": min_ms,
        "series": series,
        "cases": [report],
    })
    .to_string();
    match OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)
        .and_then(|mut file| file.write_all(bytes.as_bytes()))
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Cannot write the benchmark report: {error}");
            ExitCode::from(1)
        }
    }
}

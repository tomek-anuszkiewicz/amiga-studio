//! Run the same standalone guest as the GUI, with deterministic host input.

#[path = "../host.rs"]
mod host;

use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use config::VideoStandard;
use machine_loop::A500Machine;
use serde_json::json;

fn image(machine: &A500Machine, path: &Path) -> std::io::Result<()> {
    let frame = &machine.memory_bus.denise.frame_builder;
    let mut out = BufWriter::new(std::fs::File::create(path)?);
    write!(out, "P6\n{} {}\n255\n", frame.width, frame.height)?;
    for pixel in frame
        .frame_buffer()
        .chunks_exact(frame.row_stride())
        .flat_map(|row| &row[..frame.width as usize])
    {
        out.write_all(&[(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8])?;
    }
    out.flush()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 1 || args.iter().any(|arg| arg == "--help") {
        println!(
            "Usage: mixed_load_fps audit|bench|peak [--fields N] [--warmup N] [--series N] [--ntsc] [--output DIRECTORY]\n\
             Defaults: 32 warmup fields, audit 32 fields or bench 120 fields x 3 series.\n\
             Output: JSON report and final PPM image, outside the timed interval.\n\
             DMA counts are selected owner CCKs; CPU ownership includes unclaimed slots.\n\
             Benchmark includes deterministic input and audio draining, excludes GUI/pacing."
        );
        return Ok(());
    }
    if args[1] == "peak" {
        if args.len() != 2 {
            return Err("Peak FPS uses the fixed PAL workload and observation horizon".into());
        }
        let standard = VideoStandard::Pal;
        let mut machine = host::machine(standard);
        let origin = Instant::now();
        println!(
            "{}",
            host::peak(&mut machine, standard, || Ok(origin.elapsed()))?
        );
        return Ok(());
    }
    let audit = match args[1].as_str() {
        "audit" => true,
        "bench" => false,
        _ => return Err("Expected audit or bench; use --help".into()),
    };
    let mut fields = if audit { 32 } else { host::BENCH_FIELDS };
    let mut warmup = host::WARMUP_FIELDS;
    let mut series = if audit { 1 } else { host::BENCH_SERIES };
    let mut standard = VideoStandard::Pal;
    let mut output = None;
    let mut index = 2;
    while index < args.len() {
        match args[index].as_str() {
            "--ntsc" => standard = VideoStandard::Ntsc,
            option @ ("--fields" | "--warmup" | "--series" | "--output") => {
                index += 1;
                let value = args.get(index).ok_or("Missing option value")?;
                match option {
                    "--fields" => fields = value.parse()?,
                    "--warmup" => warmup = value.parse()?,
                    "--series" => series = value.parse()?,
                    _ => output = Some(std::path::PathBuf::from(value)),
                }
            }
            _ => return Err("Unknown option; use --help".into()),
        }
        index += 1;
    }
    if fields == 0 || series == 0 || (audit && series != 1) {
        return Err("Fields and series must be positive; audit uses one series".into());
    }
    let mut machine = host::machine(standard);
    let report = if audit {
        audit_scene(&mut machine, standard, warmup, fields)?
    } else {
        let origin = Instant::now();
        let report = host::benchmark(&mut machine, standard, warmup, fields, series, || {
            origin.elapsed().as_secs_f64()
        })?;
        if let Some(timings) = report["series_seconds"].as_array() {
            for (run, seconds) in timings
                .iter()
                .filter_map(serde_json::Value::as_f64)
                .enumerate()
            {
                println!(
                    "series={} fields={} seconds={seconds:.6} ms_per_field={:.6} fields_per_second={:.3}",
                    run + 1, fields, seconds * 1000.0 / fields as f64, fields as f64 / seconds
                );
            }
        }
        report
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    if let Some(directory) = output {
        std::fs::create_dir_all(&directory)?;
        std::fs::write(
            directory.join("report.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
        image(&machine, &directory.join("frame.ppm"))?;
    }
    Ok(())
}

fn audit_scene(
    machine: &mut A500Machine,
    standard: VideoStandard,
    warmup: u64,
    fields: u64,
) -> Result<serde_json::Value, &'static str> {
    let end = warmup.checked_add(fields).ok_or("Field range overflow")?;
    for field in 0..warmup {
        host::run_field(machine, field);
    }
    let before = host::progress(machine);
    let initial = machine.save_state();
    let mut activity = host::Activity::default();
    machine.load_state(&initial);
    for field in warmup..end {
        host::audit_field(machine, field, &mut activity);
    }
    let after = host::progress(machine);
    host::validate_progress(&before, &after)?;
    Ok(json!({
        "mode": "audit",
        "standard": format!("{standard:?}"),
        "warmup_fields": warmup,
        "fields_per_series": fields,
        "series_seconds": [],
        "emulated_ccks_per_series": machine.cck - initial.cck,
        "guest_before": before,
        "guest_after": after,
        "activity": activity,
        "width": machine.memory_bus.denise.frame_builder.width,
        "height": machine.memory_bus.denise.frame_builder.height,
        "pc": machine.cpu.state.instruction_pc(),
        "halted": machine.cpu.state.is_halted(),
        "stopped": machine.cpu.state.is_stopped(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, time::Duration};

    #[test]
    fn peak_trace_keeps_every_field_and_the_same_work_as_the_fixed_run() -> Result<(), &'static str>
    {
        let standard = VideoStandard::Pal;
        let mut machine = host::machine(standard);
        let at = Cell::new(Duration::ZERO);
        let report = host::peak(&mut machine, standard, || {
            let time = at.get();
            at.set(time + Duration::from_millis(200));
            Ok(time)
        })
        .map_err(|_| "Peak machine execution failed")?;
        let mut fixed_machine = host::machine(standard);
        let fixed_at = Cell::new(0.0);
        let fixed = host::benchmark(
            &mut fixed_machine,
            standard,
            host::WARMUP_FIELDS,
            host::BENCH_FIELDS,
            1,
            || {
                let time = fixed_at.get();
                fixed_at.set(time + 1.0);
                time
            },
        )?;
        let fields = report["field_boundaries_ns"]
            .as_array()
            .ok_or("Missing field data")?;
        assert_eq!(fields.len(), host::BENCH_FIELDS as usize + 1);
        assert_eq!(
            fields.last().ok_or("Missing final field")?[1],
            24_000_000_000u64
        );
        assert_eq!(report["guest_before"], fixed["guest_before"]);
        assert_eq!(report["checkpoint"]["guest"], fixed["guest_after"]);
        assert_eq!(
            report["checkpoint"]["emulated_ccks"],
            fixed["emulated_ccks_per_series"]
        );
        Ok(())
    }
}

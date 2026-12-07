#[path = "../../../benchmark_support/component_benchmark_trace.rs"]
pub mod component_benchmark_trace;

use serde::Serialize;
use serde_json::{json, Value};
use std::hint::black_box;
use std::time::Instant;

pub enum Options {
    Diagnostic { min_ms: u64, series: usize },
    Peak(component_benchmark_trace::Request),
}

pub struct Workload {
    pub id: &'static str,
    pub fixture: &'static str,
    pub unit: &'static str,
    pub expected: Value,
}

#[derive(Serialize)]
struct Sample {
    elapsed_ns: u128,
    setup_ns: u128,
    validation_ns: u128,
    batches: u64,
    observed: Value,
    verified_batch: Value,
}

#[derive(Serialize)]
pub struct Report {
    id: &'static str,
    fixture_id: &'static str,
    unit: &'static str,
    expected_per_batch: Value,
    samples: Vec<Sample>,
}

pub fn measure<State, Observation>(
    options: &Options,
    workload: Workload,
    mut prepare: impl FnMut() -> Result<State, String>,
    mut run: impl FnMut(&mut State) -> Result<Observation, String>,
    mut verify: impl FnMut(&State, &Observation) -> Result<Value, String>,
) -> Result<Report, String> {
    let expected_units = workload.expected["units"]
        .as_u64()
        .filter(|&value| value != 0)
        .ok_or("workload must declare a positive number of units")?;
    let mut execute_batch = |timed: bool| {
        let started = timed.then(Instant::now);
        let mut state = prepare()?;
        let setup_ns = started.map_or(0, |time| time.elapsed().as_nanos());

        let started = timed.then(Instant::now);
        let observed = black_box(run(black_box(&mut state))?);
        let elapsed_ns = started.map_or(0, |time| time.elapsed().as_nanos());

        let started = timed.then(Instant::now);
        let work = verify(&state, &observed)?;
        let validation_ns = started.map_or(0, |time| time.elapsed().as_nanos());
        if work["units"].as_u64() != Some(expected_units) {
            return Err("measured work does not match the expected batch size".to_owned());
        }
        Ok((elapsed_ns, setup_ns, validation_ns, work))
    };

    let (min_ms, series) = match options {
        Options::Diagnostic { min_ms, series } => (*min_ms, *series),
        Options::Peak(request) => {
            if request.measure {
                component_benchmark_trace::measure(&request.directory, || {
                    let (elapsed, _, _, _) = execute_batch(true)?;
                    Ok((elapsed, expected_units))
                })?;
            } else {
                execute_batch(false)?;
            }
            request.write_workload(
                &json!({
                    "case_id": workload.id,
                    "fixture": {"id": workload.fixture},
                    "unit": workload.unit,
                    "expected_per_batch": workload.expected,
                })
                .to_string(),
            )?;
            return Ok(Report {
                id: workload.id,
                fixture_id: workload.fixture,
                unit: workload.unit,
                expected_per_batch: workload.expected,
                samples: Vec::new(),
            });
        }
    };
    let minimum = u128::from(min_ms) * 1_000_000;
    // Warm up through one complete and verified batch.
    execute_batch(true)?;
    let mut samples = Vec::with_capacity(series);
    for _ in 0..series {
        let mut elapsed_ns = 0;
        let mut setup_ns = 0;
        let mut validation_ns = 0;
        let mut batches = 0;
        let verified_batch = loop {
            let (elapsed, setup, validation, work) = execute_batch(true)?;
            elapsed_ns += elapsed;
            setup_ns += setup;
            validation_ns += validation;
            batches += 1;
            if elapsed_ns >= minimum {
                break work;
            }
        };
        samples.push(Sample {
            elapsed_ns,
            setup_ns,
            validation_ns,
            batches,
            observed: json!({"units": batches * expected_units}),
            verified_batch,
        });
    }
    Ok(Report {
        id: workload.id,
        fixture_id: workload.fixture,
        unit: workload.unit,
        expected_per_batch: workload.expected,
        samples,
    })
}

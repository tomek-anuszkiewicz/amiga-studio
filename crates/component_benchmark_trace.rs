use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WARMUP: Duration = Duration::from_millis(250);
const OBSERVATION: Duration = Duration::from_millis(2500);
const TRACE_MAGIC: &[u8; 8] = b"AMIGACP1";

#[derive(Debug)]
pub struct Request {
    pub case: String,
    pub directory: PathBuf,
    pub measure: bool,
}

impl Request {
    pub fn parse(args: &[String]) -> Result<Option<Self>, String> {
        let args = if args.last().is_some_and(|argument| argument == "--bench") {
            &args[..args.len() - 1]
        } else {
            args
        };
        let Some(command) = args.first() else {
            return Ok(None);
        };
        let measure = match command.as_str() {
            "--prepare-final" => false,
            "--measure-final" => true,
            _ => return Ok(None),
        };
        let [_, case, directory] = args else {
            return Err(format!("Expected {command} CASE DIRECTORY"));
        };
        Ok(Some(Self {
            case: case.clone(),
            directory: PathBuf::from(directory),
            measure,
        }))
    }

    pub fn write_workload(&self, json: &str) -> Result<(), String> {
        let filename = if self.measure {
            "measured-workload.json"
        } else {
            "workload.json"
        };
        create(&self.directory.join(filename))?
            .write_all(json.as_bytes())
            .map_err(|error| error.to_string())
    }
}

pub fn measure(
    directory: &Path,
    execute: impl FnMut() -> Result<(u128, u64), String>,
) -> Result<(), String> {
    let start = Instant::now();
    let trace = collect(|| start.elapsed(), execute)?;
    trace.write(&directory.join("batches.bin"))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Trace {
    pub warmup_ns: u64,
    pub batches: Vec<[u64; 3]>,
}

pub fn collect(
    mut wall_time: impl FnMut() -> Duration,
    mut execute: impl FnMut() -> Result<(u128, u64), String>,
) -> Result<Trace, String> {
    let mut batches = Vec::with_capacity(65_536);
    let warmup_start = wall_time();
    let start = loop {
        verified_batch(&mut execute)?;
        let boundary = wall_time();
        if boundary - warmup_start >= WARMUP {
            break boundary;
        }
    };
    let mut previous_wall_ns = 0;
    loop {
        let (execution_ns, units) = verified_batch(&mut execute)?;
        let elapsed = wall_time() - start;
        let wall_ns = u64::try_from(elapsed.as_nanos()).map_err(|error| error.to_string())?;
        if wall_ns <= previous_wall_ns || execution_ns > wall_ns - previous_wall_ns {
            return Err("benchmark clock returned an invalid batch boundary".to_owned());
        }
        batches.push([wall_ns, execution_ns, units]);
        previous_wall_ns = wall_ns;
        if elapsed >= OBSERVATION {
            break;
        }
    }
    Ok(Trace {
        warmup_ns: u64::try_from((start - warmup_start).as_nanos())
            .map_err(|error| error.to_string())?,
        batches,
    })
}

fn verified_batch(
    execute: &mut impl FnMut() -> Result<(u128, u64), String>,
) -> Result<(u64, u64), String> {
    let (elapsed, units) = execute()?;
    if elapsed == 0 || units == 0 {
        return Err("verified batch has zero execution time or work units".to_owned());
    }
    Ok((
        u64::try_from(elapsed).map_err(|error| error.to_string())?,
        units,
    ))
}

fn create(path: &Path) -> Result<std::fs::File, String> {
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|error| error.to_string())
}

impl Trace {
    fn write(&self, path: &Path) -> Result<(), String> {
        let mut output = BufWriter::with_capacity(1 << 20, create(path)?);
        self.write_rows(&mut output)
            .map_err(|error| error.to_string())
    }

    fn write_rows(&self, output: &mut impl Write) -> std::io::Result<()> {
        output.write_all(TRACE_MAGIC)?;
        output.write_all(&self.warmup_ns.to_le_bytes())?;
        for batch in &self.batches {
            for value in batch {
                output.write_all(&value.to_le_bytes())?;
            }
        }
        output.flush()
    }
}

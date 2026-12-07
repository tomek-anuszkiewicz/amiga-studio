//! Run one independently loaded floppy workload on an uncapped PAL machine.

#[cfg(not(target_arch = "wasm32"))]
#[path = "../workload.rs"]
mod workload;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let name = args.next().ok_or("Pass a floppy workload name")?;
    let peak = match args.next().as_deref() {
        Some("--peak") => true,
        None => false,
        Some(_) => return Err("Pass --peak to measure completed-field windows".into()),
    };
    if args.next().is_some() {
        return Err("Unexpected floppy benchmark argument".into());
    }
    let origin = std::time::Instant::now();
    let report = workload::measure(&name, peak, || Ok(origin.elapsed()))?;
    println!("{report}");
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}

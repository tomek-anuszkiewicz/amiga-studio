//! Run one independently loaded floppy workload on an uncapped PAL machine.

#[cfg(not(target_arch = "wasm32"))]
#[path = "../workload.rs"]
mod workload;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), String> {
    let name = std::env::args()
        .nth(1)
        .ok_or("Pass a floppy workload name")?;
    let origin = std::time::Instant::now();
    let report = workload::measure(&name, || Ok(origin.elapsed()))?;
    println!("{report}");
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}

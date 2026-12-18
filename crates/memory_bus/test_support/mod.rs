//! Standalone CPU bus fixtures enabled for tests and CPU benchmarks.

mod linear_memory;
mod recording_bus;

pub use crate::cpu_bus::{traced_cpu_bus, Transfer};
pub use linear_memory::{BusAccessSize, RecordedTransaction, TestMemoryBus};
pub use recording_bus::{Access, RecordingBus};

//! Commands, input, owner events and immutable pictures for one emulation worker.

#[cfg(feature = "fps-benchmark")]
pub mod fps;
#[cfg(not(target_arch = "wasm32"))]
pub use host::media::{read_native_adf, read_native_kickstart, same_native_file};
mod host;
pub mod host_runtime;
#[cfg(not(target_arch = "wasm32"))]
pub use host::library;
mod shared;
mod worker;
pub use host_runtime::{
    queues, start, Frontend, HostRuntimeError, Lifecycle, Startup, Wake, WorkerEnds,
};
pub use worker::playback::{MAX_SPEED, MIN_SPEED};

#[cfg(not(target_arch = "wasm32"))]
pub use shared::inspection;
pub use shared::{
    clock, commands, input, input_mapping, keys, machine_config, media, player_config, rtc_battery,
    save_metadata, video,
};

#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
pub use worker::test_support;

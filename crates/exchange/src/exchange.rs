//! Commands, input, owner events and immutable pictures for one emulation worker.

#[cfg(feature = "fps-benchmark")]
pub mod fps;
pub mod host_clock;
pub mod host_keys;
#[cfg(not(target_arch = "wasm32"))]
pub use host::host_media::read_native_adf;
mod host;
pub mod host_runtime;
pub mod host_video;
pub mod input_mapping;
#[cfg(not(target_arch = "wasm32"))]
pub mod library_media;
pub mod machine_config;
pub mod media;
pub mod player_config;
pub mod rtc_battery;
mod shared;
mod worker;
pub use host_runtime::{
    queues, start, Frontend, HostRuntimeError, Lifecycle, Startup, Wake, WorkerEnds,
};
pub use worker::playback::{MAX_SPEED, MIN_SPEED};

pub use host::save_catalog;
#[cfg(not(target_arch = "wasm32"))]
pub use shared::host_inspection;
pub use shared::{host_commands, host_input, save_metadata};

#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
pub use worker::test_support;

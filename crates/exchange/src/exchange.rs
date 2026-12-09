//! Commands, input, owner events and immutable pictures for one emulation worker.

#[cfg(feature = "fps-benchmark")]
pub mod fps;
pub mod host_clock;
pub mod host_commands;
mod host_failure;
#[cfg(not(target_arch = "wasm32"))]
mod host_gamepads;
pub mod host_input;
#[cfg(not(target_arch = "wasm32"))]
pub mod host_inspection;
pub mod host_keys;
mod host_media;
#[cfg(not(target_arch = "wasm32"))]
pub use host_media::read_native_adf;
mod host_owner;
pub mod host_runtime;
pub mod host_video;
pub mod input_mapping;
#[cfg(not(target_arch = "wasm32"))]
pub mod library_media;
pub mod machine_config;
pub mod media;
pub mod player_config;
pub mod rtc_battery;
#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
#[path = "../tests/support/test_support.rs"]
pub mod test_support;

mod playback;
pub mod save_metadata;

pub use host_runtime::{
    queues, start, Frontend, HostRuntimeError, Lifecycle, Startup, Wake, WorkerEnds,
};
pub use playback::{MAX_SPEED, MIN_SPEED};

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/test_player_input.rs"]
mod test_player_input;

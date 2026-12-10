//! Own the emulated machine and dispatch work received from Exchange.

pub mod input;
mod machine;
#[cfg(all(not(target_arch = "wasm32"), test))]
pub use machine::MachineOwner;
pub mod playback;
pub mod save_codec;
mod scheduler;
mod startup;
pub use scheduler::{WorkerLoop, WorkerWait};

#[cfg(all(target_arch = "wasm32", feature = "browser-test-observation"))]
#[path = "../../tests/support/browser_owner_observation.rs"]
mod browser_owner_observation;

#[cfg(all(
    not(target_arch = "wasm32"),
    any(test, feature = "native-test-observation")
))]
#[path = "../../tests/support/test_support.rs"]
pub mod test_support;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_host_runtime_regressions.rs"]
mod test_host_runtime_regressions;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../tests/support/test_player_input.rs"]
mod test_player_input;

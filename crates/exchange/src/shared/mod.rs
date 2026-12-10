//! Detached protocol values and directional queue endpoints.

mod bindings;
pub mod clock;
pub mod commands;
pub mod failure;
pub mod input;
pub mod input_mapping;
#[cfg(not(target_arch = "wasm32"))]
pub mod inspection;
pub mod keys;
pub mod machine_config;
pub mod media;
pub mod player_config;
pub mod queues;
pub mod rtc_battery;
pub mod save_metadata;
pub mod startup;
pub mod storage;
pub mod video;

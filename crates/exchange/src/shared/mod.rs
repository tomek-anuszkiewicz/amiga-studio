//! Detached protocol values and directional queue endpoints.

mod bindings;
pub mod host_commands;
pub mod host_failure;
pub mod host_input;
#[cfg(not(target_arch = "wasm32"))]
pub mod host_inspection;
pub mod queues;
pub mod save_metadata;
pub mod startup;
pub mod storage;

//! Visible views and widgets shared by their renderers.

mod disk_selector;
mod disk_warning;
pub use disk_warning::render_disk_clock_warning;
pub mod game;
pub mod help;
#[cfg(not(target_arch = "wasm32"))]
mod save_catalog;
mod session_manager;
#[cfg(not(target_arch = "wasm32"))]
mod start_state_undo;
#[cfg(not(target_arch = "wasm32"))]
pub mod studio;

mod storage;

const LIBRARY_LABEL: &str = if cfg!(target_arch = "wasm32") {
    "Game & saves"
} else {
    "Library"
};
const CONFIGURATION_LABEL: &str = if cfg!(target_arch = "wasm32") {
    "Controls"
} else {
    "Configurations"
};

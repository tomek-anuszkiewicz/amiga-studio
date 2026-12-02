//! Visible views and widgets shared by their renderers.

mod disk_selector;
pub(crate) mod game;
pub(crate) mod help;
#[cfg(not(target_arch = "wasm32"))]
mod save_catalog;
mod session_manager;
#[cfg(not(target_arch = "wasm32"))]
mod start_state_undo;
pub(crate) mod studio;

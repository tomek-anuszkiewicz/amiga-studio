//! Host-side queue consumers, input and platform storage adapters.

#[cfg(target_arch = "wasm32")]
pub mod browser;
pub mod disk_dispatch;
mod frontend;
pub use frontend::FrameReady;
#[cfg(not(target_arch = "wasm32"))]
pub mod floppy_log;
#[cfg(not(target_arch = "wasm32"))]
mod gamepads;
#[cfg(not(target_arch = "wasm32"))]
pub use gamepads::collect_native_gamepad;
mod input;
pub mod save_catalog;

#[cfg(not(target_arch = "wasm32"))]
pub mod host_gamepads;
#[path = "../host_media/mod.rs"]
pub mod host_media;

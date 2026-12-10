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
#[cfg(not(target_arch = "wasm32"))]
pub mod library;
pub mod media;
#[cfg(not(target_arch = "wasm32"))]
pub mod native_gamepads;

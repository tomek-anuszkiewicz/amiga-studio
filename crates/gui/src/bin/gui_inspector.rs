//! Native Developer Studio inspector and frame capture.

#[cfg(not(target_arch = "wasm32"))]
#[path = "gui_inspector/native.rs"]
mod native;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    native::run()
}

// Trunk builds package targets; the browser application lives in the GUI library.
#[cfg(target_arch = "wasm32")]
fn main() {}

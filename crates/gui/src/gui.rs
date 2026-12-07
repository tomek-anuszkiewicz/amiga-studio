//! Amiga 500 Player and native Developer Studio
//!
//! Immediate-mode user interface using eframe and egui for native and browser builds.
//! Acts purely as the visual presentation and interaction layer (View), delegating
//! execution orchestration to the resident machine owner.

pub mod app;
pub mod app_host;
mod app_lifecycle;
mod browser_package;
mod configuration_bindings;
#[cfg(not(target_arch = "wasm32"))]
mod configuration_delete;
pub mod configuration_edit;
#[cfg(not(target_arch = "wasm32"))]
mod disk_import;
#[cfg(not(target_arch = "wasm32"))]
pub mod file_actions;
#[cfg(not(target_arch = "wasm32"))]
pub mod game_library;
mod host_clock;
pub mod host_commands;
mod host_failure;
#[cfg(not(target_arch = "wasm32"))]
mod host_gamepads;
pub mod host_input;
#[cfg(not(target_arch = "wasm32"))]
pub mod host_inspection;
pub mod host_keys;
mod host_media;
pub mod host_owner;
pub mod host_runtime;
pub mod host_video;
pub mod input_mapping;
#[cfg(not(target_arch = "wasm32"))]
mod inspection;
pub mod keyboard_input;
#[cfg(not(target_arch = "wasm32"))]
mod kickstarts;
mod layout;
#[cfg(not(target_arch = "wasm32"))]
mod library_catalog;
#[cfg(not(target_arch = "wasm32"))]
pub mod library_edit;
#[cfg(not(target_arch = "wasm32"))]
pub mod library_refresh;
pub mod playback;
pub mod player;
pub mod player_config;
#[cfg(feature = "fps-benchmark")]
#[path = "../../../tests/fps/runners/gui/session.rs"]
pub mod session;
mod shortcuts;
#[cfg(not(target_arch = "wasm32"))]
mod start_state_storage;
pub mod theme;
mod video_frame;
#[cfg(not(target_arch = "wasm32"))]
pub mod window_keyboard;
pub mod window_pointer;

pub use app::{EmulatorApp, UserPreferences, ViewAppearance};
#[cfg(not(target_arch = "wasm32"))]
pub use browser_package::write_browser_package;
#[cfg(not(target_arch = "wasm32"))]
pub use host_commands::{EditRegister, ViewMode};
#[cfg(not(target_arch = "wasm32"))]
pub use layout::studio::{workspace::disassembly::DisasmEditState, StudioView};
pub use theme::AppTheme;
pub use video_frame::ScreenScale;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn start() -> Result<(), JsValue> {
    console_error_panic_hook::set_once();

    #[cfg(feature = "fps-benchmark")]
    let create_app = session::browser::app_creator().await?;
    #[cfg(not(feature = "fps-benchmark"))]
    let create_app: eframe::AppCreator<'_> = Box::new(|cc| Ok(Box::new(EmulatorApp::new(cc))));
    let web_options = eframe::WebOptions {
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let runner = eframe::WebRunner::new();

    let window = web_sys::window().ok_or_else(|| JsValue::from_str("No global `window` exists"))?;
    let document = window
        .document()
        .ok_or_else(|| JsValue::from_str("Should have a document on window"))?;
    let element = document
        .get_element_by_id("amiga_canvas")
        .ok_or_else(|| JsValue::from_str("Should have #amiga_canvas on document"))?;
    let canvas = element
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .map_err(|_| JsValue::from_str("#amiga_canvas is not an HtmlCanvasElement"))?;

    runner
        .start(canvas, web_options, create_app)
        .await
        .map_err(|e| JsValue::from_str(&format!("Failed to start eframe: {:?}", e)))
}

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::{prelude::wasm_bindgen, JsValue};

// Link the Player as one Wasm binary so Cargo can apply LTO at its final link.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn start() -> Result<(), JsValue> {
    gui::start().await
}

fn main() {}

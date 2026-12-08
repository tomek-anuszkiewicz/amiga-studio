//! Worker entry points for the opt-in browser verification build.

use super::with_web_owner;
use wasm_bindgen::prelude::{wasm_bindgen, JsValue};

#[wasm_bindgen]
pub fn host_worker_observe(quick_restore: bool) -> Result<String, JsValue> {
    with_web_owner(|owner| owner.worker.observe_browser_owner(quick_restore))
        .map_err(JsValue::from_str)?
        .map_err(|error| JsValue::from_str(&error))
}

#[wasm_bindgen]
pub fn host_worker_observe_video() -> Result<String, JsValue> {
    with_web_owner(|owner| owner.worker.observe_video(&owner.ports))
        .map_err(JsValue::from_str)?
        .map_err(|error| JsValue::from_str(&error))
}

#[wasm_bindgen]
pub fn host_worker_arm_emulation_failure() -> Result<(), JsValue> {
    with_web_owner(|owner| owner.worker.arm_emulation_failure()).map_err(JsValue::from_str)
}

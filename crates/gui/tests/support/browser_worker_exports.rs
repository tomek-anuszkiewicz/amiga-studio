//! Worker entry points for the opt-in browser verification build.

use super::WEB_OWNER;
use wasm_bindgen::prelude::{wasm_bindgen, JsValue};

#[wasm_bindgen]
pub fn host_worker_observe(quick_restore: bool) -> Result<String, JsValue> {
    let slot = WEB_OWNER
        .try_lock()
        .map_err(|_| JsValue::from_str("Machine owner is busy"))?;
    let owner = slot
        .as_ref()
        .ok_or_else(|| JsValue::from_str("Machine owner is missing"))?;
    owner
        .worker
        .observe_browser_owner(quick_restore)
        .map_err(|error| JsValue::from_str(&error))
}

#[wasm_bindgen]
pub fn host_worker_arm_emulation_failure() -> Result<(), JsValue> {
    let mut slot = WEB_OWNER
        .try_lock()
        .map_err(|_| JsValue::from_str("Machine owner is busy"))?;
    let owner = slot
        .as_mut()
        .ok_or_else(|| JsValue::from_str("Machine owner is missing"))?;
    owner.worker.arm_emulation_failure();
    Ok(())
}

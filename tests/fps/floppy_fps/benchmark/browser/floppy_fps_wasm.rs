//! Browser-worker entry point for the uncapped floppy workloads.

#[cfg(target_arch = "wasm32")]
#[path = "../workload.rs"]
mod workload;

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::time::Duration;
    use wasm_bindgen::prelude::{wasm_bindgen, JsValue};

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = performance, js_name = now)]
        fn performance_now() -> f64;
    }

    #[wasm_bindgen]
    pub fn run_floppy(name: &str, peak: bool) -> Result<String, JsValue> {
        super::workload::measure(name, peak, || {
            Duration::try_from_secs_f64(performance_now() / 1000.0)
                .map_err(|error| error.to_string())
        })
        .map(|report| report.to_string())
        .map_err(|error| JsValue::from_str(&error))
    }
}

fn main() {}

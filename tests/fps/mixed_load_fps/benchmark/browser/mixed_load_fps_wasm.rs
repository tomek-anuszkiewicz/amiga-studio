//! Browser-worker entry point for the uncapped Mixed Load FPS benchmark.

#[cfg(target_arch = "wasm32")]
#[path = "../host.rs"]
mod host;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn performance_now() -> f64;
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn run_mixed_load_fps(peak: bool) -> Result<String, JsValue> {
    let standard = config::VideoStandard::Pal;
    let mut machine = host::machine(standard);
    if peak {
        return host::peak(&mut machine, standard, || {
            std::time::Duration::try_from_secs_f64(performance_now() / 1000.0)
                .map_err(|error| error.to_string())
        })
        .map(|report| report.to_string())
        .map_err(|error| JsValue::from_str(&error));
    }
    host::benchmark(
        &mut machine,
        standard,
        host::WARMUP_FIELDS,
        host::BENCH_FIELDS,
        host::BENCH_SERIES,
        || performance_now() / 1000.0,
    )
    .map(|report| report.to_string())
    .map_err(JsValue::from_str)
}

fn main() {}

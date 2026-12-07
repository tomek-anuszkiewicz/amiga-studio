"""Measure Floppy FPS with a module worker in a headless browser."""

from ...execution import WEB_FLOPPY, browser_bench


def measure(url, browser, workload):
    stem = WEB_FLOPPY.module
    return browser_bench(url, browser, "floppy_worker.js", inputs={
        "moduleUrl": f"{stem}.js", "wasmUrl": f"{stem}_bg.wasm", "workload": workload, "peak": True,
    })

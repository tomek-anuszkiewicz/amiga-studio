"""Measure the floppy engine with a module worker in a headless browser."""

from ...execution import WEB_FLOPPY, browser_bench, chromium, chromium_settings, distribution_server


def browser_worker(artifacts, executable, workload, *, peak=False):
    from playwright.sync_api import sync_playwright

    dist, digest = artifacts.web(WEB_FLOPPY)
    with distribution_server()(dist) as url, sync_playwright() as playwright, chromium(
        playwright, executable, headless=True,
    ) as browser:
        browser_settings = chromium_settings(browser.version, headless=True)
        browser_settings["launch_mode"] = "module-worker"
        stem = WEB_FLOPPY.module
        raw = browser_bench(url, browser, "floppy_worker.js",
                            inputs={"moduleUrl": f"{stem}.js", "wasmUrl": f"{stem}_bg.wasm",
                                    "workload": workload, **({"peak": True} if peak else {})})
    return raw, browser_settings, digest

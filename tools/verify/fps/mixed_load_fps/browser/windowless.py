"""Measure the Mixed Load FPS machine loop in a headless browser worker."""

from ... import execution


def measure(compatibility, url, playwright, executable):
    with execution.chromium(playwright, executable, headless=True) as browser:
        compatibility["browser"] = execution.chromium_settings(browser.version, headless=True)
        return execution.browser_bench(url, browser, "mixed_load_fps_worker.js")

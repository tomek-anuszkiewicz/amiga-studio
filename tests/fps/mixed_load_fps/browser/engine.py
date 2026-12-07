"""Measure Mixed Load FPS in a headless browser worker."""

from ...execution import browser_bench


def measure(url, browser):
    return browser_bench(url, browser, "mixed_load_fps_worker.js?peak")

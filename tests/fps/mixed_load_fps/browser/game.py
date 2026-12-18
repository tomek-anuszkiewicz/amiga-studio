"""Observe Mixed Load FPS in the browser Game window."""

import json

from ... import execution


def browser_game(url, page, game_id):
    execution.install_peak_game_input(page, game_id)
    errors, workers = [], []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.on("worker", lambda worker: workers.append(worker.url))
    page.goto(url, timeout=execution.SAMPLE_TIMEOUT * 1000)
    page.wait_for_function("window.amigaGameFpsResult || window.amigaGameFpsInput",
                           polling=250, timeout=execution.SAMPLE_TIMEOUT * 1000)
    if page.evaluate("Boolean(window.amigaGameFpsInput)"):
        raise RuntimeError("Browser Game received input during the measurement")
    result = json.loads(page.evaluate("window.amigaGameFpsResult"))
    if not result.get("error"):
        result["browser_device_scale_factor"] = execution.validate_browser_game(page, errors, workers)
    return result

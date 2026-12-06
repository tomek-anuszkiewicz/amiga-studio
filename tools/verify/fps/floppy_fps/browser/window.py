"""Boot floppy FPS fixtures in foreground Chromium with real ADF file access."""

import json
from tempfile import TemporaryDirectory

from ...execution import (
    SAMPLE_TIMEOUT, WEB_GAME, chromium_launch_options, chromium_settings, distribution_server,
    install_peak_game_input,
)


def measure(row, artifacts, executable, rom, disposable, workload, *, sync_playwright):
    dist, digest = artifacts.web(WEB_GAME)
    row["artifact_sha256"] = digest
    with distribution_server()(dist) as url, sync_playwright() as playwright:
        raw, version, device_scale_factor = browser_floppy_game(
            url, playwright.chromium, executable, rom, disposable, workload,
        )
    browser_settings = chromium_settings(version, headless=False)
    browser_settings["launch_mode"] = "persistent-context"
    browser_settings["device_scale_factor"] = device_scale_factor
    row["compatibility"]["browser"] = browser_settings
    return raw


def wait_for_stage(page, condition, message, *, timeout=10_000, allow_failed_report=False):
    from playwright.sync_api import TimeoutError

    try:
        page.wait_for_function(
            f"{condition} || window.amigaGameFpsResult || window.amigaGameFpsInput || workerReport.failures.length",
            polling=100,
            timeout=timeout,
        )
    except TimeoutError as error:
        raise RuntimeError(message) from error
    if page.evaluate("Boolean(window.amigaGameFpsInput)"):
        raise RuntimeError("Browser Game received input during the measurement")
    failures = page.evaluate("workerReport.failures")
    if failures:
        raise RuntimeError(f"Browser machine worker failed: {failures[0]}")
    raw = page.evaluate("window.amigaGameFpsResult")
    if raw and not allow_failed_report and (error := json.loads(raw)["error"]):
        raise RuntimeError(error)


def install_fullscreen_shortcut(context):
    # Register before the app's capture listener, which handles guest keys.
    context.add_init_script("""(() => {
        let awaitingRelease = false;
        function release(event) {
            if (event.code !== "KeyF" || !awaitingRelease) return;
            event.preventDefault();
            event.stopImmediatePropagation();
            window.removeEventListener("keyup", release, true);
        }
        function enter(event) {
            if (event.code !== "KeyF" || !event.isTrusted || !window.amigaFloppyGameReady) return;
            event.preventDefault();
            event.stopImmediatePropagation();
            window.removeEventListener("keydown", enter, true);
            awaitingRelease = true;
            const canvas = document.getElementById("amiga_canvas");
            const active = navigator.userActivation.isActive;
            canvas.requestFullscreen().then(
                () => window.amigaFloppyFullscreenRequest = {active, error: null},
                error => window.amigaFloppyFullscreenRequest = {active, error: String(error)},
            );
        }
        window.addEventListener("keydown", enter, true);
        window.addEventListener("keyup", release, true);
    })()""")


def enter_fullscreen(page):
    page.keyboard.press("f")
    wait_for_stage(page, "window.amigaFloppyFullscreenRequest", "Fullscreen request did not complete")
    request = page.evaluate("window.amigaFloppyFullscreenRequest")
    if request["error"]:
        raise RuntimeError(f"Could not enter Game fullscreen: {request['error']}")
    if not request["active"]:
        raise RuntimeError("The Game fullscreen request lacked user activation")
    wait_for_stage(page, "window.amigaGameFpsArmed", "Game did not start in focused fullscreen")


def count_closed_writes(observations):
    modes = observations.get("writerModes", [])
    closes = [event for event, _ in observations["events"] if event in ("closing", "committed")]
    if any(mode != "exclusive" for mode in modes):
        raise ValueError("The browser did not use an exclusive writer for every ADF update")
    if closes != ["closing", "committed"] * len(modes):
        raise ValueError("The browser reported an unfinished or failed ADF writer close")
    return len(modes)


def browser_floppy_game(url, chromium, executable, rom_path, adf_path, workload, *, peak=False):
    from browser_player_workflow import (
        VIEWPORT_DEVICE_SCALE_FACTOR,
        click,
        observe_selected_disk_handle,
        persistent_player_context,
        start_page,
        supply_kickstart,
        supply_local_disk_handle,
    )

    launch_options = chromium_launch_options(chromium, executable, headless=False)
    with TemporaryDirectory(prefix="chrome-", dir=adf_path.parent) as profile:
        context = persistent_player_context(
            chromium, executable, profile, write_guard=1, launch_options=launch_options,
        )
        try:
            install_fullscreen_shortcut(context)
            if peak:
                install_peak_game_input(context)
            context.add_init_script(f"window.amigaFloppyGameWorkload = {json.dumps(workload)};")
            errors = []
            page = start_page(context, url, errors)
            page.bring_to_front()
            cdp = context.new_cdp_session(page)
            try:
                # Browser.version in nonpersistent Playwright launches omits the product name.
                version = cdp.send("Browser.getVersion")["product"].rsplit("/", 1)[-1]
            finally:
                cdp.detach()
            supply_kickstart(page, rom_path)
            supply_local_disk_handle(context, page, adf_path, "granted")
            observe_selected_disk_handle(page)
            click(page, "Start")
            wait_for_stage(
                page, "window.amigaFloppyGameMounted",
                "Manual Setup did not start Game with the authorized external ADF",
            )
            click(page, "DF0 Read only")
            wait_for_stage(page, "window.amigaFloppyGameReady", "Game did not confirm writable DF0")
            enter_fullscreen(page)
            wait_for_stage(
                page, "window.amigaGameFpsResult", "Browser Game did not finish its floppy sample",
                timeout=SAMPLE_TIMEOUT * 1000, allow_failed_report=True,
            )
            result = json.loads(page.evaluate("window.amigaGameFpsResult"))
            if result["error"]:
                return result, version, VIEWPORT_DEVICE_SCALE_FACTOR
            if errors:
                result["error"] = f"Browser Game page failed: {errors[0]}"
            elif not page.evaluate(
                "document.fullscreenElement?.id === 'amiga_canvas' && "
                "document.hasFocus() && document.visibilityState === 'visible'",
            ):
                result["error"] = "The Game surface lost foreground fullscreen before reporting"
            else:
                try:
                    exclusive_writes = count_closed_writes(page.evaluate("window.testAdfIo"))
                except ValueError as error:
                    result["error"] = str(error)
                else:
                    result["browser_file"] = {
                        "permission": page.evaluate("window.testAdfRequest.result"),
                        "exclusive_writes_closed": exclusive_writes,
                    }
            return result, version, VIEWPORT_DEVICE_SCALE_FACTOR
        finally:
            context.close()

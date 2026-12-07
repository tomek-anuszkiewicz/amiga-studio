"""Boot floppy FPS fixtures in foreground Chromium with the production disk store."""

import json
from tempfile import TemporaryDirectory

from ...execution import (
    BROWSER_DF0_ID, FLOPPY_DEVICE_SCALE, FLOPPY_VIEWPORT, SAMPLE_TIMEOUT,
    chromium_launch_options, install_peak_game_input, validate_browser_game,
)
from ...observations import disk_observations
from ..suite import expected_write_adf


def wait_for_stage(page, condition, message, *, timeout=10_000, allow_failed_report=False):
    from playwright.sync_api import TimeoutError

    try:
        page.wait_for_function(
            f"{condition} || window.amigaGameFpsResult || window.amigaGameFpsInput || "
            "window.amigaFloppyWorkerFailure",
            polling=100,
            timeout=timeout,
        )
    except TimeoutError as error:
        raise RuntimeError(message) from error
    if page.evaluate("Boolean(window.amigaGameFpsInput)"):
        raise RuntimeError("Browser Game received input during the measurement")
    if failure := page.evaluate("window.amigaFloppyWorkerFailure"):
        raise RuntimeError(f"Browser machine worker failed: {failure}")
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


def reopen_disk(context, url, game_id, disk_id, expected_length):
    """Read the real disk record in a fresh document at the same origin."""
    probe = context.new_page()
    probe_url = url + "fps-storage-observation"
    probe.route(probe_url, lambda route: route.fulfill(content_type="text/html", body=""))
    try:
        probe.goto(probe_url)
        return probe.evaluate("""async ({gameId, diskId, expectedLength}) => {
            const db = await new Promise((resolve, reject) => {
                const open = indexedDB.open('amiga-player', 1);
                open.onupgradeneeded = () => open.transaction.abort();
                open.onerror = () => reject(open.error);
                open.onsuccess = () => resolve(open.result);
            });
            try {
                const record = await new Promise((resolve, reject) => {
                    const transaction = db.transaction('disks', 'readonly');
                    const read = transaction.objectStore('disks').get([gameId, diskId]);
                    transaction.oncomplete = () => resolve(read.result);
                    transaction.onabort = () => reject(transaction.error);
                });
                if (record === undefined) return null;
                if (!(record.bytes instanceof Uint8Array) || record.bytes.length !== expectedLength) {
                    throw new Error('The saved disk record has an invalid ADF type or length');
                }
                return {base: record.base, revision: record.revision, request: record.request,
                        bytes: Array.from(record.bytes)};
            } finally {
                db.close();
            }
        }""", {"gameId": game_id, "diskId": disk_id, "expectedLength": expected_length})
    finally:
        probe.close()


def check_reopened_adf(workload, pristine, packaged, record, base):
    if workload == "read":
        if record is not None:
            raise ValueError("The read workload unexpectedly published an IndexedDB disk record")
        if packaged != pristine:
            raise ValueError("The reopened read workload ADF differs from the original image")
        return {"source": "package", "adf": disk_observations(packaged)}
    if record is None:
        raise ValueError("No committed IndexedDB ADF record was found after Game paused")
    revision, request = record.get("revision"), record.get("request")
    if (record.get("base") != base or type(revision) is not int or revision < 1
            or not isinstance(request, str) or not request):
        raise ValueError("The IndexedDB disk record has the wrong base or lacks a committed revision")
    written = bytes(record["bytes"])
    if written != expected_write_adf(pristine):
        raise ValueError("The committed IndexedDB ADF differs from the expected full scratch update")
    return {"source": "indexeddb", "revision": revision, "adf": disk_observations(written)}


def browser_floppy_game(url, chromium, executable, directory, game_id, workload, pristine):
    from playwright.sync_api import Error as BrowserError

    launch_options = chromium_launch_options(chromium, executable, headless=False)
    launch_options["args"].append(f"--force-device-scale-factor={FLOPPY_DEVICE_SCALE}")
    with TemporaryDirectory(prefix="chrome-", dir=directory) as profile:
        context = chromium.launch_persistent_context(
            profile, viewport=FLOPPY_VIEWPORT, device_scale_factor=FLOPPY_DEVICE_SCALE, **launch_options,
        )
        try:
            install_fullscreen_shortcut(context)
            install_peak_game_input(context, game_id)
            context.add_init_script(f"""
                window.amigaFloppyGameWorkload = {json.dumps(workload)};
                window.Worker = class extends Worker {{
                    constructor(url, options) {{
                        super(url, options);
                        if (new URL(url, location.href).pathname.endsWith('/machine_worker.js')) {{
                            this.addEventListener('message', ({{data}}) => {{
                                if (data.type === 'failed') window.amigaFloppyWorkerFailure = data.message;
                            }});
                        }}
                    }}
                }};
            """)
            page = context.new_page()
            errors, workers = [], []
            page.on("pageerror", lambda error: errors.append(str(error)))
            page.on("worker", lambda worker: workers.append(worker.url))
            try:
                page.bring_to_front()
                cdp = context.new_cdp_session(page)
                try:
                    # Browser.version in nonpersistent Playwright launches omits the product name.
                    version = cdp.send("Browser.getVersion")["product"].rsplit("/", 1)[-1]
                finally:
                    cdp.detach()
                page.goto(url, timeout=SAMPLE_TIMEOUT * 1000)
                wait_for_stage(page, "window.amigaFloppyGameReady", "Package did not start Game with writable DF0")
                if not page.evaluate("""({width, height, scale}) => {
                    const canvas = document.getElementById('amiga_canvas');
                    const rect = canvas.getBoundingClientRect();
                    return rect.x === 0 && rect.y === 0 && rect.width === width && rect.height === height
                        && canvas.width === width * scale && canvas.height === height * scale
                        && devicePixelRatio === scale;
                }""", {**FLOPPY_VIEWPORT, "scale": FLOPPY_DEVICE_SCALE}):
                    raise RuntimeError("The floppy Game canvas differs from the configured viewport and scale")
                enter_fullscreen(page)
                wait_for_stage(
                    page, "window.amigaGameFpsResult", "Browser Game did not finish its floppy sample",
                    timeout=SAMPLE_TIMEOUT * 1000, allow_failed_report=True,
                )
                result = json.loads(page.evaluate("window.amigaGameFpsResult"))
                if result["error"]:
                    return result, version
                try:
                    if not page.evaluate(
                        "document.fullscreenElement?.id === 'amiga_canvas' && "
                        "document.hasFocus() && document.visibilityState === 'visible'",
                    ):
                        raise RuntimeError("The Game surface lost foreground fullscreen before reporting")
                    result["browser_device_scale_factor"] = validate_browser_game(page, errors, workers)
                    if result["browser_device_scale_factor"] != FLOPPY_DEVICE_SCALE:
                        raise RuntimeError("The floppy Game browser device scale differs from the configured scale")
                    packaged = (bytes(page.evaluate("Array.from(window.amigaGameFpsBaseAdf)"))
                                if workload == "read" else None)
                except (BrowserError, RuntimeError) as error:
                    result["error"] = str(error)
                    return result, version
            finally:
                page.close()
            try:
                record = reopen_disk(context, url, game_id, BROWSER_DF0_ID, len(pristine))
                result["reopened_adf"] = check_reopened_adf(
                    workload, pristine, packaged, record, result["package_boot"]["base_adf_sha256"],
                )
            except (BrowserError, ValueError) as error:
                result["error"] = str(error)
            return result, version
        finally:
            context.close()

"""Launch a foreground browser to measure Mixed Load FPS Game sessions."""

import json

from ... import execution
from ...execution import SAMPLE_TIMEOUT, install_peak_game_input


def measure(compatibility, url, playwright, settings, adf, series, record_sample):
    with execution.chromium(playwright, settings.browser_executable, headless=False) as browser:
        compatibility["browser"] = execution.chromium_settings(browser.version, headless=False)
        for _ in range(series):
            record_sample(browser_game(url, browser, settings.kickstart_bytes, adf))


def install_browser_media(page, url, rom_bytes, adf):
    # Serve the inputs only to this page. The distribution and loopback server
    # directory contain only built assets.
    rom_url = url + "game-fps-input/rom"
    disk_url = url + "game-fps-input/disk"

    try:
        disk_bytes = adf.read_bytes()
    except OSError:
        raise FileNotFoundError("Game boot media became unreadable before browser launch.") from None

    def serve(route, body):
        route.fulfill(body=body, content_type="application/octet-stream",
                      headers={"cache-control": "no-store"})

    page.route(rom_url, lambda route: serve(route, rom_bytes))
    page.route(disk_url, lambda route: serve(route, disk_bytes))
    page.add_init_script("""
        if (window === window.top) {
            const readMedia = async (url, label) => {
                const response = await fetch(url, {cache: 'no-store'});
                if (!response.ok) throw new Error(`Unable to load ${label}`);
                return new Uint8Array(await response.arrayBuffer());
            };
            window.amigaGameFpsMedia = Promise.all([
                readMedia(ROM_URL, 'Kickstart ROM'),
                readMedia(DISK_URL, 'Mixed Load FPS ADF'),
            ]).then(([rom, disk]) => ({rom, disk}));
        }
    """.replace("ROM_URL", json.dumps(rom_url)).replace("DISK_URL", json.dumps(disk_url)))


def browser_game(url, browser, rom_bytes, adf, *, peak=False):
    page = browser.new_page(no_viewport=True)
    if peak:
        install_peak_game_input(page)
    errors, workers = [], []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.on("worker", lambda worker: workers.append(worker.url))
    page.add_init_script("""
        const checkFocus = () => {
            if (window.amigaGameFpsArmed && !window.amigaGameFpsResult) {
                window.amigaGameFpsLostFocus = true;
            }
        };
        window.addEventListener('blur', checkFocus);
        document.addEventListener('visibilitychange', () => { if (document.hidden) checkFocus(); });
    """)
    try:
        install_browser_media(page, url, rom_bytes, adf)
        page.goto(url, timeout=SAMPLE_TIMEOUT * 1000)
        page.bring_to_front()
        page.wait_for_function("window.amigaGameFpsResult || window.amigaGameFpsLostFocus || window.amigaGameFpsInput", polling=250,
                               timeout=SAMPLE_TIMEOUT * 1000)
        if page.evaluate("Boolean(window.amigaGameFpsLostFocus)"):
            raise RuntimeError("Browser Game lost focus")
        if peak and page.evaluate("Boolean(window.amigaGameFpsInput)"):
            raise RuntimeError("Browser Game received input during the measurement")
        result = json.loads(page.evaluate("window.amigaGameFpsResult"))
        if result.get("error"):
            return result
        if errors or not any(url.endswith("/machine_worker.js") for url in workers):
            raise RuntimeError(f"Browser Game worker or page failed. Workers {workers}. Errors {errors}.")
        page.evaluate("""() => {
            const canvas = document.getElementById('amiga_canvas');
            const gl = canvas.getContext('webgl2') ?? canvas.getContext('webgl');
            if (!gl) throw new Error('Game canvas has no WebGL renderer');
        }""")
        return result
    finally:
        page.close()

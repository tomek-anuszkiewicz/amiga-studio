"""Open a fresh Chromium Game session without activating its window."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from urllib.request import urlopen

from . import execution, game_window


OCCLUSION_FLAG = "--disable-backgrounding-occluded-windows"


def executable_path(chromium, executable):
    options = execution.chromium_launch_options(chromium, executable, headless=False)
    if "executable_path" in options:
        return options["executable_path"]
    if sys.platform == "win32":
        paths = (Path(os.environ[name]) / "Google/Chrome/Application/chrome.exe"
                 for name in ("LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)") if name in os.environ)
    elif sys.platform == "darwin":
        paths = (root / "Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
                 for root in (Path("/"), Path.home()))
    else:
        paths = (Path(path) for path in (shutil.which("google-chrome"), "/opt/google/chrome/chrome") if path)
    if path := next((path for path in paths if path.is_file()), None):
        return str(path)
    raise FileNotFoundError(f"Install Chromium through Playwright or set {execution.BROWSER_ENV}.")


def target_options(endpoint, *, windows):
    with urlopen(f"{endpoint}/json/protocol", timeout=game_window.STARTUP_TIMEOUT) as response:
        protocol = json.load(response)
    domain = next(domain for domain in protocol["domains"] if domain["domain"] == "Target")
    command = next(command for command in domain["commands"] if command["name"] == "createTarget")
    parameters = {parameter["name"] for parameter in command["parameters"]}
    options = {"url": "about:blank", "newWindow": True}
    if "focus" in parameters:
        # Select the tab in its own window while leaving the OS window inactive.
        options["focus"] = False
    elif windows and "background" in parameters:
        options["background"] = True
    else:
        raise RuntimeError("Chromium cannot create an inactive Game window. Update the benchmark browser.")
    if windows:
        if "windowState" not in parameters:
            raise RuntimeError("Chromium cannot create a minimized Game window. Update the benchmark browser.")
        options["windowState"] = "minimized"
    return options


def debugging_endpoint(profile):
    try:
        port, *_ = (profile / "DevToolsActivePort").read_text(encoding="ascii").splitlines()
    except (FileNotFoundError, ValueError):
        return None
    return f"http://127.0.0.1:{int(port)}"


@contextmanager
def background_game(chromium, executable, directory, *, floppy):
    from playwright.sync_api import Error as BrowserError

    windows = sys.platform == "win32"
    with TemporaryDirectory(prefix="chrome-", dir=directory) as temporary:
        profile = Path(temporary)
        launch = [
            executable_path(chromium, executable), f"--user-data-dir={profile}",
            "--remote-debugging-port=0", "--remote-debugging-address=127.0.0.1",
            "--no-first-run", "--no-default-browser-check", "--no-startup-window",
            "--window-size=1600,1000", OCCLUSION_FLAG,
        ]
        if floppy:
            launch.append(f"--force-device-scale-factor={execution.FLOPPY_DEVICE_SCALE}")
        with subprocess.Popen(launch, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                              creationflags=subprocess.CREATE_NO_WINDOW if windows else 0) as process:
            try:
                def started():
                    if (code := process.poll()) is not None:
                        raise RuntimeError(f"Chromium exited {code} during Game startup.")
                    return debugging_endpoint(profile)

                endpoint = game_window.wait_for_window_step(started, "Chromium startup without a window")
                options = target_options(endpoint, windows=windows)
                # The default context retains real document focus and uses the fresh disk profile.
                with chromium.connect_over_cdp(endpoint, no_defaults=True,
                                               timeout=game_window.STARTUP_TIMEOUT * 1000) as browser:
                    cdp = browser.new_browser_cdp_session()
                    try:
                        context, = browser.contexts
                        with context.expect_page(timeout=game_window.STARTUP_TIMEOUT * 1000) as new_page:
                            cdp.send("Target.createTarget", options)
                        page = new_page.value
                        if windows:
                            window = game_window.wait_for_window_step(
                                lambda: game_window.windows_game_window(process.pid), "the browser Game window",
                            )
                            game_window.reveal_browser_window(window)
                        if floppy:
                            page.set_viewport_size(execution.FLOPPY_VIEWPORT)
                        version = cdp.send("Browser.getVersion")["product"].rsplit("/", 1)[-1]
                        yield page, version
                    finally:
                        try:
                            cdp.send("Browser.close")
                        except BrowserError:
                            if browser.is_connected():
                                raise
            finally:
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()

"""Select Chromium and retain diagnostics for the served browser tests."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

from playwright.sync_api import Error as PlaywrightError


REPO_ROOT = Path(__file__).resolve().parents[3]
TEMP_ROOT = REPO_ROOT / ".agent/tmp"
DIST = TEMP_ROOT / "web-dist"
VIEWPORT_DEVICE_SCALE_FACTOR = 1
BROWSER_FLAGS = [
    "--enable-webgl", "--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader",
]


def fixed_viewport_launch_options(options):
    # Playwright sets the page scale. Chromium can still report canvas
    # backing pixels at its own scale. Set both scales so canvas drawing
    # matches CSS pointer coordinates.
    scale_flag = f"--force-device-scale-factor={VIEWPORT_DEVICE_SCALE_FACTOR}"
    return {**options, "args": [*options.get("args", []), scale_flag]}


def chromium_options(chromium, executable=None):
    options = fixed_viewport_launch_options({"headless": True, "args": BROWSER_FLAGS})
    if executable:
        return {**options, "executable_path": executable}
    configured = os.environ.get("AMIGA_FPS_BROWSER_EXECUTABLE")
    if configured:
        path = Path(configured).expanduser().resolve()
        return {**options, "executable_path": str(path)}
    path = Path(chromium.executable_path)
    if path.is_file():
        return {**options, "executable_path": str(path)}
    return {**options, "channel": "chrome"}


def require_distribution(directory):
    if not (directory / "index.html").is_file():
        raise FileNotFoundError(
            f"Browser distribution missing at {directory}. Build it with python tools/web.py build"
        )


@contextmanager
def browser_test_output(name):
    TEMP_ROOT.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix=f"{name}-", dir=TEMP_ROOT) as directory:
        output = Path(directory)
        try:
            yield output
        except Exception:
            failure = output.with_name(output.name + "-failure")
            output.rename(failure)
            print(f"Browser diagnostics: {failure.relative_to(REPO_ROOT)}", file=sys.stderr)
            raise


@contextmanager
def observed_context(context, output, screenshot="failure.png"):
    output.mkdir(parents=True, exist_ok=True)
    events = []
    context.on("console", lambda message: events.append({"type": message.type, "text": message.text}))
    context.on("weberror", lambda error: events.append({"type": "page error", "text": str(error.error)}))
    try:
        yield context
    except Exception:
        if context.pages:
            try:
                context.pages[-1].screenshot(path=str(output / screenshot), timeout=2000)
            except PlaywrightError as error:
                events.append({"type": "screenshot error", "text": str(error)})
        (output / "browser-events.json").write_text(json.dumps(events, indent=2), encoding="utf-8")
        raise
    finally:
        context.close()

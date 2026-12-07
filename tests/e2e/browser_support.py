"""Select Chromium and retain diagnostics for the served browser tests."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
from shutil import copyfile
import subprocess
import sys
from tempfile import TemporaryDirectory

from playwright.sync_api import Error as PlaywrightError


REPO_ROOT = Path(__file__).resolve().parents[2]
TEMP_ROOT = REPO_ROOT / ".agent/tmp"
DIST = TEMP_ROOT / "web-dist"
OBSERVATION_DIST = TEMP_ROOT / "web-test-observation"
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


def chromium_options(chromium, executable=None, *, visible=False):
    options = fixed_viewport_launch_options({"headless": not visible, "args": BROWSER_FLAGS})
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
        build = ("python tests/e2e/browser_support.py build" if directory == OBSERVATION_DIST else
                 "python tools/app.py browser build")
        raise FileNotFoundError(
            f"Browser distribution missing at {directory}. Build it with {build}"
        )


def build_observation_distribution():
    env = os.environ.copy()
    for name in ("TRUNK_CONFIG", "TRUNK_BUILD_EXAMPLE", "TRUNK_BUILD_ALL_FEATURES"):
        env.pop(name, None)
    env.update(TRUNK_BUILD_DIST=str(OBSERVATION_DIST), TRUNK_BUILD_FEATURES="browser-test-observation")
    subprocess.run([sys.executable, "tools/app.py", "browser", "build"], cwd=REPO_ROOT, env=env, check=True)
    worker = OBSERVATION_DIST / "machine_worker.js"
    source = worker.read_text(encoding="utf-8")
    marker = "            if (event.data?.type === 'adf-result')"
    assert source.count(marker) == 1, "The worker message handler changed"
    injection = "            if (replyToOwnerObservation(event.data)) return;\n"
    worker.write_text(
        'import {replyToOwnerObservation} from "./browser_owner_observation.js";\n'
        + source.replace(marker, injection + marker), encoding="utf-8",
    )
    copyfile(REPO_ROOT / "crates/gui/tests/support/browser_owner_observation.js",
             OBSERVATION_DIST / "browser_owner_observation.js")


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


if __name__ == "__main__":
    if sys.argv[1:] != ["build"]:
        raise SystemExit("Use python tests/e2e/browser_support.py build to prepare the observation distribution")
    build_observation_distribution()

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
    required = ("index.html", "index.js", "index.wasm", "machine_worker.js")
    missing = [name for name in required if not (directory / name).is_file()]
    if missing:
        build = ("python tests/e2e/browser_support.py build" if directory == OBSERVATION_DIST else
                 "python tools/web.py build")
        raise FileNotFoundError(
            f"Browser distribution at {directory} is missing {', '.join(missing)}. Build it with {build}"
        )


def write_library_fixture(root, game_id, title, rom, *, disks=(), mounted=(None, None, None, None),
                          configuration=None, mappings=None, manifest=None):
    """Prepare one native Library with synthetic firmware and declared media."""
    game = root / game_id
    media = game / "disks"
    media.mkdir(parents=True)
    kickstarts = root / "kickstarts"
    kickstarts.mkdir()
    (kickstarts / "fixture.rom").write_bytes(rom)

    profile = {
        "id": "standard", "name": "Standard A500", "preset": "Standard1Mb", "video": "Pal",
        "rom": "kickstarts/fixture.rom", "drives": [True, False, False, False],
        "ports": [
            {"device": "Mouse", "source": "SystemMouse"},
            {"device": "Joystick", "source": {"Keyboard": "arrows"}},
        ],
        "mouse_sensitivity": 1.0, "keyboard": [],
        "frontend": {"release": "", "pause": "F5", "save": "F6", "load": "F9"},
        "gamepad_shortcuts": [],
        **(configuration or {}),
    }
    if mappings is None:
        mappings = [{
            "id": "arrows", "name": "Arrow keys", "keys": [76, 77, 79, 78, 49, 50],
            "buttons": [12, 13, 14, 15, 0, 1], "axes": [0, 1], "threshold": 0.5,
        }]
    (root / "configurations.json").write_text(json.dumps({
        "configurations": [profile], "mappings": mappings, "next_mapping_id": 1,
    }), encoding="utf-8")

    entries = []
    for disk, contents in disks:
        (media / disk["filename"]).write_bytes(contents)
        entries.append(disk)
    (game / "game.json").write_text(json.dumps({
        "id": game_id, "title": title, "configuration": profile["id"],
        "disks": entries, "mounted": mounted, **(manifest or {}),
    }), encoding="utf-8")
    return game


def build_browser_distribution(directory, *, game=None, observation=False):
    command = [sys.executable, "tools/web.py", "build"]
    if game is not None:
        command.append(str(game.resolve()))
    command += ["--output", str(directory.resolve())]
    if observation:
        command += ["--features", "browser-test-observation"]
    subprocess.run(command, cwd=REPO_ROOT, check=True)
    require_distribution(directory)
    if observation:
        add_owner_observation(directory)


def add_owner_observation(directory):
    worker = directory / "machine_worker.js"
    source = worker.read_text(encoding="utf-8")
    marker = "        onmessage = event => {\n"
    assert source.count(marker) == 1, "The worker message handler changed"
    injection = "            if (replyToOwnerObservation(event.data)) return;\n"
    worker.write_text(
        'import {replyToOwnerObservation} from "./browser_owner_observation.js";\n'
        + source.replace(marker, marker + injection), encoding="utf-8",
    )
    copyfile(REPO_ROOT / "crates/gui/tests/support/browser_owner_observation.js",
             directory / "browser_owner_observation.js")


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
    build_browser_distribution(OBSERVATION_DIST, observation=True)

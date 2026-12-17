"""Shared build, launch and reporting for the FPS suites."""

from dataclasses import dataclass, field
import importlib.metadata
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

from kickstarts.kickstart_copy import KICKSTART_PATH, read_kickstart
from tools.native_pgo import cargo_artifact, cargo_messages, prepare_native_build
from tools.repository import REPO_ROOT
from tools.web import local_web_build_overrides
from performance_evidence import benchmark_cargo_environment, incremental_override_present, sha256
from worker_processes import run_windows_job

TEMP_ROOT = REPO_ROOT / ".agent/tmp/fps"
WEB_LAUNCHER = Path("tools/web.py")
BUILD_TIMEOUT = 900
SAMPLE_TIMEOUT = 90
BROWSER_ENV = "AMIGA_FPS_BROWSER_EXECUTABLE"
GAME_FEATURE = "fps-benchmark"
NATIVE_LIBRARY_BOOT_MODE = "library-start-df0"
BROWSER_PACKAGE_BOOT_MODE = "package-start-df0"
BROWSER_DISK_STORAGE = "indexeddb"
BROWSER_DF0_ID = "benchmark-df0"
FLOPPY_VIEWPORT = {"width": 1280, "height": 800}
FLOPPY_DEVICE_SCALE = 1
LOCAL_OVERRIDES_REASON = "FPS reference comparison requires the standard release settings."


@dataclass(frozen=True)
class Settings:
    kickstart_rom: Path
    browser_executable: Path | None
    kickstart_bytes: bytes | None = field(repr=False)


def optional_path(name):
    value = os.environ.get(name)
    try:
        return Path(value).expanduser().resolve() if value else None
    except (OSError, RuntimeError, ValueError):
        raise ValueError(f"The path in {name} could not be resolved.") from None


def command(args, *, env=None, timeout=BUILD_TIMEOUT, windows_process_tree=False, build_wasm=None):
    if windows_process_tree and os.name == "nt":
        completed = run_windows_job(args, cwd=REPO_ROOT, env=env, timeout=timeout)
    else:
        completed = subprocess.run(args, cwd=REPO_ROOT, env=env, timeout=timeout, capture_output=True)
    if completed.returncode and build_wasm is not None and local_build_overrides(build_wasm):
        raise RuntimeError(f"FPS build exited {completed.returncode} with local release overrides.")
    stdout, stderr = (stream.decode("utf-8", errors="replace").replace("\r\n", "\n").replace("\r", "\n")
                      for stream in (completed.stdout, completed.stderr))
    if completed.returncode:
        detail = (stderr + "\n" + stdout).strip()
        raise RuntimeError(f"{args[0]} exited {completed.returncode}\n{detail}")
    return stdout


def native_build_command(package, kind, name, features):
    arguments = ["cargo", "build", "--locked", "--release", "-p", package, f"--{kind}", name,
                 "--message-format=json"]
    if features:
        arguments.extend(("--features", ",".join(features)))
    return arguments


def native_artifact(output, build):
    for row in cargo_messages(output):
        if row.get("reason") == "compiler-message" and row["message"].get("rendered"):
            print(row["message"]["rendered"], end="", file=sys.stderr)
    artifact = cargo_artifact(output, build.settings)
    executable = (REPO_ROOT / artifact["executable"]).resolve()
    return executable, build.artifact_identity(executable, artifact["profile"])


def build_native(package, kind, name, features=(), *, training=None):
    arguments = native_build_command(package, kind, name, features)
    if training is not None:
        executable, _, identity = training.build(package, kind, name, "release", features, arguments)
        return executable, identity
    build = prepare_native_build(REPO_ROOT, package=package, kind=kind, name=name, cargo_profile="release",
                                 features=features, environment=benchmark_cargo_environment())
    output = command([*arguments, "--target", build.target], env=build.environment, build_wasm=False)
    return native_artifact(output, build)


def local_build_overrides(wasm=False):
    if incremental_override_present():
        return True
    if wasm:
        return local_web_build_overrides(os.environ)
    overrides = {"CARGO_BUILD_TARGET", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS", "RUSTFLAGS",
                 "RUSTC", "CARGO_BUILD_RUSTC"}
    return any(
        name in overrides or name.startswith("CARGO_PROFILE_RELEASE_")
        or (name.startswith("CARGO_TARGET_") and not name.startswith("CARGO_TARGET_WASM")
            and name.endswith(("_RUSTFLAGS", "_LINKER", "_RUNNER")))
        for name, value in os.environ.items() if value
    )


def build_settings(wasm=False):
    toolchain = ["+nightly"] if wasm else []
    compiler = command(["rustc", *toolchain, "-vV"], timeout=30)
    settings = {"profile": "release",
                "compiler": "\n".join(line for line in compiler.splitlines()
                                      if not line.startswith("host:")).strip(),
                "cargo": command(["cargo", *toolchain, "-V"], timeout=30).strip()}
    if local_build_overrides(wasm):
        settings["local_overrides"] = True
    if wasm:
        settings.update(trunk=command(["trunk", "--version"], timeout=30).strip(),
                        target="wasm32-unknown-unknown", shared_memory=True)
    return settings


def chromium_settings(version, *, headless):
    return {"engine": "Chromium", "version": version,
            "playwright": importlib.metadata.version("playwright"), "headless": headless,
            "window_size": [1600, 1000], "normal_background_throttling": True}


def chromium_launch_options(chromium, executable, *, headless):
    if executable is None:
        bundled = Path(chromium.executable_path)
        launch_options = {"executable_path": str(bundled)} if bundled.is_file() else {"channel": "chrome"}
    else:
        launch_options = {"executable_path": str(executable)}
    return dict(
        **launch_options, headless=headless, args=["--window-size=1600,1000"],
        ignore_default_args=["--disable-background-timer-throttling",
                             "--disable-backgrounding-occluded-windows",
                             "--disable-renderer-backgrounding"],
        timeout=SAMPLE_TIMEOUT * 1000,
    )


def chromium(playwright, executable, *, headless):
    return playwright.chromium.launch(**chromium_launch_options(playwright.chromium, executable, headless=headless))


def positive_number(number):
    return type(number) in (int, float) and math.isfinite(number) and number > 0


def windows_game_window(pid):
    import ctypes
    from ctypes import wintypes

    user32 = ctypes.windll.user32
    callback_type = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    user32.EnumWindows.argtypes = (callback_type, wintypes.LPARAM)
    user32.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
    user32.IsWindowVisible.argtypes = (wintypes.HWND,)
    windows = []

    @callback_type
    def visible_window(handle, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(handle, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(handle):
            windows.append(handle)
            return False
        return True

    user32.EnumWindows(visible_window, 0)
    return next(iter(windows), None)


def request_windows_game_focus(window):
    import ctypes
    from ctypes import wintypes

    user32 = ctypes.windll.user32
    user32.GetForegroundWindow.restype = wintypes.HWND
    user32.SetForegroundWindow.argtypes = (wintypes.HWND,)
    return user32.GetForegroundWindow() == window or bool(user32.SetForegroundWindow(window))


def native_game(executable, directory, rom, *, adf, extra_env=None, environment=None):
    output = directory / "result.json"
    log = directory / "application.log"
    directory.mkdir()
    env = {**(os.environ if environment is None else environment),
           "AMIGA_GAME_FPS_ROM": str(rom), "AMIGA_GAME_FPS_ADF": str(adf),
           "AMIGA_GAME_FPS_RESULT": str(output)}
    env.pop("AMIGA_FLOPPY_FPS", None)
    env.pop("AMIGA_GAME_FPS_PEAK", None)
    env.update(extra_env or {})
    with log.open("wb") as stream, subprocess.Popen(
        [executable], cwd=REPO_ROOT, env=env, stdout=stream, stderr=subprocess.STDOUT,
    ) as process:
        try:
            deadline = time.monotonic() + SAMPLE_TIMEOUT
            if sys.platform == "win32":
                startup_deadline = time.monotonic() + 5
                while process.poll() is None and time.monotonic() < startup_deadline:
                    window = windows_game_window(process.pid)
                    if window is not None:
                        if not request_windows_game_focus(window):
                            print("[INFO] Bring the Amiga Studio Game window to the foreground.",
                                  flush=True)
                        break
                    time.sleep(0.05)
            code = process.wait(timeout=max(0, deadline - time.monotonic()))
        except subprocess.TimeoutExpired as error:
            process.kill()
            process.wait()
            detail = log.read_text(encoding="utf-8", errors="replace").strip()
            message = f"Native Game did not finish within {SAMPLE_TIMEOUT} seconds."
            raise TimeoutError(f"{message}\n{detail}" if detail else message) from error
        except BaseException:
            process.kill()
            process.wait()
            raise
    if code or not output.is_file():
        raise RuntimeError(f"Game application exited {code} without a result\n"
                           f"{log.read_text(encoding='utf-8', errors='replace')}")
    return json.loads(output.read_text(encoding="utf-8"))


def private_path_pattern(settings, *additional_paths):
    # Child diagnostics may render paths with native separators, forward slashes
    # or escaped backslashes. Keep the surrounding failure details in the report.
    spellings = set()
    for path in filter(None, (settings.kickstart_rom, settings.browser_executable, *additional_paths)):
        for variant in (str(path), path.as_posix()):
            spellings.update((variant, json.dumps(variant, ensure_ascii=False)[1:-1]))
    if not spellings:
        return None
    alternatives = "|".join(re.escape(path) for path in sorted(spellings, key=len, reverse=True))
    return re.compile(alternatives, re.IGNORECASE if os.name == "nt" else 0)


def redact_paths(text, pattern):
    return pattern.sub("[private path]", text) if pattern else text


def redact_diagnostics(value, pattern):
    if isinstance(value, list):
        for item in value:
            redact_diagnostics(item, pattern)
    elif isinstance(value, dict):
        for key, item in value.items():
            if key in ("error", "reason", "missing_input") and isinstance(item, str):
                value[key] = redact_paths(item, pattern)
            else:
                redact_diagnostics(item, pattern)



@dataclass(frozen=True)
class WebTarget:
    module: str
    html: str
    example: str


WEB_MIXED_LOAD_FPS = WebTarget(
    "machine_loop",
    "tests/fps/mixed_load_fps/benchmark/browser/mixed_load_fps.html",
    "mixed_load_fps_wasm",
)
WEB_FLOPPY = WebTarget("machine_loop", "tests/fps/floppy_fps/benchmark/browser/floppy.html", "floppy_fps_wasm")


class Artifacts:
    """Reuse prepared inputs and target builds, including setup failures."""

    def __init__(self, directory):
        self.directory = directory
        self.prepared = {}

    def get(self, target, prepare):
        if target not in self.prepared:
            try:
                self.prepared[target] = prepare()
            except Exception as error:
                self.prepared[target] = error
        result = self.prepared[target]
        if isinstance(result, Exception):
            raise result
        return result

    def web(self, target):
        dist = self.directory / target.example
        return self.get(target, lambda: (dist, web_build(dist, target)))


def build_game(*, training=None):
    return build_native("gui", "bin", "amiga-studio", (GAME_FEATURE,), training=training)


def web_build(dist, target, *, root=REPO_ROOT, execute=command, timeout=BUILD_TIMEOUT):
    config = dist.with_suffix(".toml")
    html = root / target.html
    config.write_text(f"[build]\ntarget = {json.dumps(html.as_posix())}\n"
                      "filehash = false\ninject_scripts = false\n", encoding="utf-8")
    run_web_build(root, ["--engine-config", str(config), "--engine-example", target.example,
                         "--output", str(dist)], execute, timeout)
    return sha256(dist / f"{target.module}_bg.wasm")


def run_web_build(root, arguments, execute, timeout):
    env = benchmark_cargo_environment()
    for name in tuple(env):
        if name.startswith("TRUNK_"):
            del env[name]
    env["TRUNK_SKIP_VERSION_CHECK"] = "true"
    execute([sys.executable, str(root / WEB_LAUNCHER), "build", *arguments],
            env=env, timeout=timeout, windows_process_tree=True, build_wasm=True)


def build_browser_game(dist, case_id, adf, rom, *, writable,
                       root=REPO_ROOT, execute=command, timeout=BUILD_TIMEOUT):
    """Build the case through the production Library package command."""
    game_id = case_id.lower()
    with tempfile.TemporaryDirectory(dir=dist.parent, prefix="library-") as directory:
        library = Path(directory)
        game = library / game_id
        disks = game / "disks"
        disks.mkdir(parents=True)
        (library / "kickstarts").mkdir()
        (library / "kickstarts" / "kickstart.rom").write_bytes(rom)
        disk = disks / adf.name
        disk.write_bytes(adf.read_bytes())
        manifest = {
            "id": game_id, "title": f"{case_id} FPS workload", "configuration": "standard",
            "disks": [{"id": BROWSER_DF0_ID, "filename": disk.name, "allow_writing": writable}],
            "mounted": [BROWSER_DF0_ID, None, None, None], "start_states": [],
        }
        configuration = {
            "id": "standard", "name": "Standard A500", "preset": "Standard1Mb", "video": "Pal",
            "rom": "kickstarts/kickstart.rom", "drives": [True, False, False, False],
            "ports": [{"device": "Mouse", "source": "SystemMouse"},
                      {"device": "Joystick", "source": {"Keyboard": "arrows"}}],
            "mouse_sensitivity": 1.0, "keyboard": [], "gamepad_shortcuts": [],
            "frontend": {"release": "", "pause": "F5", "save": "F6", "load": "F9"},
        }
        arrows = {
            "id": "arrows", "name": "Arrow keys", "keys": [0x4C, 0x4D, 0x4F, 0x4E, 0x31, 0x32],
            "buttons": [12, 13, 14, 15, 0, 1], "axes": [0, 1], "threshold": 0.5,
        }
        catalog = {"configurations": [configuration], "mappings": [arrows]}
        (game / "game.json").write_text(json.dumps(manifest), encoding="utf-8")
        (library / "configurations.json").write_text(json.dumps(catalog), encoding="utf-8")
        receipt = library / "receipt.json"
        run_web_build(root, [str(game), "--output", str(dist), "--features", GAME_FEATURE,
                             "--receipt", str(receipt)], execute, timeout)
        observed = json.loads(receipt.read_bytes())
        expected = {
            "game_id": game_id,
            "rom_sha256": sha256(library / "kickstarts" / "kickstart.rom"),
            "disks": [{"id": BROWSER_DF0_ID, "filename": disk.name, "sha256": sha256(adf)}],
            "start_states": [],
            "module_sha256": sha256(dist / "index.wasm"),
        }
        if any(observed.get(key) != value for key, value in expected.items()):
            raise ValueError(f"{case_id} package receipt does not match the verified ROM, ADF and module.")
    return dist


def distribution_server():
    directory = str(REPO_ROOT / "crates/gui/tests")
    if directory not in sys.path:
        sys.path.insert(0, directory)
    from browser_test_server import serve_distribution
    return serve_distribution


def browser_bench(url, browser, worker, *, inputs=None):
    page = browser.new_page(no_viewport=True)
    try:
        page.goto(url, timeout=SAMPLE_TIMEOUT * 1000)
        page.evaluate("""({script, inputs, timeout}) => {
            const worker = new Worker(script, {type: 'module'});
            const complete = result => {
                clearTimeout(timer);
                worker.terminate();
                window.fpsWorkerResult = result;
            };
            const timer = setTimeout(() => complete({error: 'Worker timed out'}), timeout);
            worker.onmessage = event => complete(event.data);
            worker.onerror = event => complete({error: event.message || 'Worker failed'});
            worker.onmessageerror = () => complete({error: 'Unreadable worker result'});
            if (inputs) {
                worker.postMessage({
                    ...inputs,
                    moduleUrl: new URL(inputs.moduleUrl, location.href).href,
                    wasmUrl: new URL(inputs.wasmUrl, location.href).href
                });
            }
        }""", {"script": worker, "inputs": inputs, "timeout": SAMPLE_TIMEOUT * 1000})
        page.wait_for_function("window.fpsWorkerResult !== undefined", polling=250,
                               timeout=SAMPLE_TIMEOUT * 1000)
        result = page.evaluate("window.fpsWorkerResult")
        if not isinstance(result, dict):
            raise ValueError("Worker returned an unreadable FPS result")
        if result.get("error"):
            raise RuntimeError(result["error"])
        return result["report"]
    finally:
        page.close()


def install_peak_game_input(target, game_id):
    target.add_init_script(f"window.amigaGameFpsGame = {json.dumps(game_id)};")
    target.add_init_script("""
        window.amigaGameFpsPeak = true;
        const interruptGameFps = event => {
            if (event.isTrusted && window.amigaGameFpsArmed && !window.amigaGameFpsResult) {
                window.amigaGameFpsInput = true;
            }
        };
        for (const event of ['pointermove', 'pointerdown', 'pointerup', 'wheel',
                             'keydown', 'keyup', 'touchstart', 'drop']) {
            window.addEventListener(event, interruptGameFps, true);
        }
    """)


def validate_browser_game(page, errors, workers):
    if errors or not any(url.endswith("/machine_worker.js") for url in workers):
        raise RuntimeError(f"Browser Game worker or page failed. Workers {workers}. Errors {errors}.")
    return page.evaluate("""() => {
        const canvas = document.getElementById('amiga_canvas');
        const gl = canvas.getContext('webgl2') ?? canvas.getContext('webgl');
        if (!gl) throw new Error('Game canvas has no WebGL renderer');
        return devicePixelRatio;
    }""")

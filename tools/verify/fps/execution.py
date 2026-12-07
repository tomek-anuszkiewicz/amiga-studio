"""Shared build, launch and reporting for the FPS suites."""

from dataclasses import dataclass, field
import hashlib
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

from execution import VERIFIER_LOG_PATH
from kickstart_fixture import KICKSTART_PATH, read_kickstart
from repository import REPO_ROOT, git
from worker_processes import run_windows_job

TEMP_ROOT = REPO_ROOT / ".agent/tmp/fps"
WEB_LAUNCHER = Path("tools/web.py")
BUILD_TIMEOUT = 900
SAMPLE_TIMEOUT = 90
BROWSER_ENV = "AMIGA_FPS_BROWSER_EXECUTABLE"
GAME_FEATURE = "fps-benchmark"
NATIVE_LIBRARY_BOOT_MODE = "library-start-df0"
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


def load_settings(root, *, game):
    kickstart = read_kickstart(root) if game else None
    return Settings((root / KICKSTART_PATH).resolve(), optional_path(BROWSER_ENV), kickstart)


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


def find_executable(output, name="mixed_load_fps", kind="example"):
    executable = None
    for line in output.splitlines():
        row = json.loads(line)
        if row.get("reason") == "compiler-message" and row["message"].get("rendered"):
            print(row["message"]["rendered"], end="", file=sys.stderr)
        target = row.get("target", {})
        if target.get("name") == name and kind in target.get("kind", []):
            if row.get("reason") == "compiler-artifact":
                executable = row["executable"]
    if executable is None:
        raise ValueError(f"Cargo did not report the {name} executable")
    return executable


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source_identity(*, excluded_dirs=()):
    revision = git(REPO_ROOT, "rev-parse", "HEAD").decode().strip()
    diff = git(REPO_ROOT, "diff", "--no-ext-diff", "--binary", "HEAD")
    untracked = git(REPO_ROOT, "ls-files", "--others", "--exclude-standard", "-z").split(b"\0")
    active_log = os.environ.get(VERIFIER_LOG_PATH)
    active_log = Path(active_log).resolve() if active_log else None
    excluded = tuple(Path(directory).resolve() for directory in excluded_dirs)
    digest = hashlib.sha256(diff)
    dirty = bool(diff)
    for name in sorted(filter(None, untracked)):
        path = REPO_ROOT / name.decode("utf-8")
        # A redirected command log can grow inside the checkout during this run.
        if path == active_log or any(path.is_relative_to(directory) for directory in excluded):
            continue
        dirty = True
        digest.update(name + b"\0")
        digest.update(sha256(path).encode())
    return {"revision": revision, "worktree_sha256": digest.hexdigest(),
            "dirty": dirty}


def local_build_overrides(wasm=False):
    flags_override = "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS" if wasm else "RUSTFLAGS"
    overrides = ("CARGO_BUILD_TARGET", "CARGO_ENCODED_RUSTFLAGS", flags_override)
    return any(name in os.environ for name in overrides) or any(
        name.startswith("CARGO_PROFILE_RELEASE_") for name in os.environ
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


def native_game(executable, directory, rom, *, adf, extra_env=None):
    output = directory / "result.json"
    log = directory / "application.log"
    directory.mkdir()
    env = {**os.environ, "AMIGA_GAME_FPS_ROM": str(rom), "AMIGA_GAME_FPS_ADF": str(adf),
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
    html: str | None = None
    example: str | None = None


WEB_GAME = WebTarget("gui")
WEB_MIXED_LOAD_FPS = WebTarget(
    "machine_loop",
    "tests/fps/mixed_load_fps/benchmark/browser/mixed_load_fps.html",
    "mixed_load_fps_wasm",
)
WEB_FLOPPY = WebTarget("save_state", "tests/fps/floppy_fps/benchmark/browser/floppy.html", "floppy_fps_wasm")


class Artifacts:
    """Reuse the release build for a target, including its setup failure."""

    def __init__(self, directory):
        self.directory = directory
        self.builds = {}

    def get(self, target, build):
        if target not in self.builds:
            try:
                self.builds[target] = build()
            except Exception as error:
                self.builds[target] = error
        result = self.builds[target]
        if isinstance(result, Exception):
            raise result
        return result

    def web(self, target):
        dist = self.directory / target.module
        return self.get(target, lambda: (dist, web_build(dist, target)))


def build_game():
    output = command(["cargo", "build", "--locked", "--release", "-p", "gui", "--bin",
                      "amiga-studio", "--features", GAME_FEATURE,
                      "--message-format=json-render-diagnostics"], build_wasm=False)
    return Path(find_executable(output, "amiga-studio", "bin"))


def web_build(dist, target, *, root=REPO_ROOT, execute=command, timeout=BUILD_TIMEOUT):
    env = os.environ.copy()
    for name in ("TRUNK_CONFIG", "TRUNK_BUILD_EXAMPLE", "TRUNK_BUILD_FEATURES"):
        env.pop(name, None)
    env.update(TRUNK_BUILD_DIST=str(dist), TRUNK_SKIP_VERSION_CHECK="true")
    if target.example is None:
        env["TRUNK_BUILD_FEATURES"] = GAME_FEATURE
    else:
        html = root / target.html
        config = dist.with_suffix(".toml")
        config.write_text(f"[build]\ntarget = {json.dumps(html.as_posix())}\n"
                          "filehash = false\ninject_scripts = false\n", encoding="utf-8")
        env.update(TRUNK_CONFIG=str(config), TRUNK_BUILD_EXAMPLE=target.example)
    execute([sys.executable, str(root / WEB_LAUNCHER), "build"],
            env=env, timeout=timeout, windows_process_tree=True, build_wasm=True)
    return sha256(dist / f"{target.module}_bg.wasm")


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


def install_peak_game_input(target):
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


def publish_report(report, path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent,
                                     prefix="fps-", suffix=".json", delete=False) as stream:
        temporary = Path(stream.name)
        try:
            json.dump(report, stream, indent=2, allow_nan=False)
            stream.write("\n")
        except BaseException:
            stream.close()
            temporary.unlink(missing_ok=True)
            raise
    try:
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)

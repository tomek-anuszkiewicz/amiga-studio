"""Prepare and run the FPS cases in the final serial performance profile."""

from copy import deepcopy
from dataclasses import dataclass
import json
import os
from pathlib import Path
import sys

from repository import REPO_ROOT

from . import execution, field_trace, final_reference, final_workload, selection
from .floppy_fps import suite as floppy
from .mixed_load_fps import suite as mixed

REFERENCE = REPO_ROOT / "benchmarks/fps_peak_reference.json"
MIXED_NATIVE = selection.MIXED_LOAD_FPS_CASES[0]
MIXED_BROWSER = selection.MIXED_LOAD_FPS_CASES[2]


def native_engine(case):
    if case.suite == selection.FLOPPY_FPS:
        return floppy.native_windowless.build_example()
    output = execution.command(
        ["cargo", "build", "--locked", "--release", "-p", "machine_loop",
         "--example", "mixed_load_fps", "--message-format=json-render-diagnostics"], build_wasm=False,
    )
    return Path(execution.find_executable(output))


def game_desktop():
    if sys.platform == "win32":
        import ctypes
        from ctypes import wintypes

        ui = ctypes.windll.user32
        ui.OpenInputDesktop.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
        ui.OpenInputDesktop.restype = wintypes.HANDLE
        ui.CloseDesktop.argtypes = (wintypes.HANDLE,)
        desktop = ui.OpenInputDesktop(0, False, 0x0001)
        if not desktop:
            raise RuntimeError("FPS Game needs access to the interactive desktop.")
        ui.CloseDesktop(desktop)
    elif sys.platform.startswith("linux") and not (os.environ.get("WAYLAND_DISPLAY") or os.environ.get("DISPLAY")):
        raise RuntimeError("FPS Game needs an interactive display session.")


def browser_preflight(executable, *, headless, fullscreen):
    from playwright.sync_api import sync_playwright

    if executable is not None and not executable.is_file():
        raise FileNotFoundError(f"{execution.BROWSER_ENV} does not name a readable Chromium executable.")
    with sync_playwright() as playwright, execution.chromium(
        playwright, executable, headless=headless,
    ) as browser:
        settings = execution.chromium_settings(browser.version, headless=headless)
        if not headless:
            page = browser.new_page(no_viewport=True)
            page.bring_to_front()
            if not page.evaluate("document.hasFocus() && document.visibilityState === 'visible'"):
                raise RuntimeError("FPS Game could not acquire a foreground browser page.")
            if fullscreen:
                page.evaluate("""
                    () => document.addEventListener('keydown', () => {
                        document.documentElement.requestFullscreen().then(
                            () => window.fpsFullscreen = true,
                            () => window.fpsFullscreen = false
                        );
                    }, {once: true})
                """)
                page.keyboard.press("f")
                page.wait_for_function("window.fpsFullscreen !== undefined", timeout=5_000)
                if not page.evaluate("window.fpsFullscreen"):
                    raise RuntimeError("Floppy FPS Game could not enter browser fullscreen.")
            page.close()
        return settings


def web_target(case):
    if case.group == "game":
        return execution.WEB_GAME
    return execution.WEB_MIXED_LOAD_FPS if case.suite == selection.MIXED_LOAD_FPS else execution.WEB_FLOPPY


def artifact_identity(path):
    if path.is_file():
        return {"sha256": execution.sha256(path)}
    files = sorted(file for file in path.rglob("*") if file.is_file())
    if not files:
        raise ValueError("The served FPS distribution is empty.")
    return {"files": {file.relative_to(path).as_posix(): execution.sha256(file) for file in files}}


def case_workload(case, build, settings):
    game = case.group == "game"
    if case.suite == selection.FLOPPY_FPS:
        adf, compatibility = floppy.case_inputs(case.id, build)
        workload = compatibility["workload"]
        sampling = {"settling_seconds": floppy.SETTLING_SECONDS,
                    "boundary_tolerance_seconds": floppy.BOUNDARY_TOLERANCE_SECONDS}
    else:
        adf = mixed.ADF if game else None
        boot_mode = "direct-chip-ram"
        if game:
            boot_mode = execution.NATIVE_LIBRARY_BOOT_MODE if case.platform == "native" else "manual-setup-df0"
        workload = {"program_sha256": execution.sha256(mixed.PROGRAM), "entry": "0x001000",
                    "standard": "PAL", "memory_mib": 1, "model": "A500",
                     "boot_mode": boot_mode}
        sampling = {"warmup_fields": mixed.WARMUP}
        if not game:
            sampling["checkpoint_fields"] = mixed.FIELDS
    if adf is not None:
        if adf.stat().st_size != 880 * 1024:
            raise ValueError(f"{case.id} requires its checked-in 880 KiB ADF.")
        workload["adf_sha256"] = execution.sha256(adf)
    if game:
        workload["rom_sha256"] = execution.sha256(settings.kickstart_rom)
        sampling["speed"] = mixed.GAME_SPEED
    return adf, workload, sampling


def launch_mode(case):
    if case.platform == "native":
        if case.group == "engine":
            return "native-uncapped"
        return "native-fullscreen" if case.suite == selection.FLOPPY_FPS else "native-foreground"
    if case.group == "engine":
        return "headless-module-worker"
    return "foreground-persistent-fullscreen" if case.suite == selection.FLOPPY_FPS else "foreground-webgl"


@dataclass(frozen=True)
class CaseSetup:
    artifact: Path
    adf: Path | None
    disposable: Path | None
    inputs: dict


class Prepared:
    def __init__(self, directory, source, settings, setups, cases, references, reference_digest, *, run_directory=None):
        self.directory = directory
        self.run_directory = run_directory or directory
        self.source = source
        self.settings = settings
        self.setups = setups
        self.selected = set(cases)
        self.references = references
        self.reference_digest = reference_digest
        self.native_evidence = None

    def evidence_inputs(self, case):
        return deepcopy(self.setups[case].inputs)

    def verify_inputs(self, case):
        setup = self.setups[case]
        if execution.source_identity(excluded_dirs=(self.run_directory,)) != self.source:
            raise ValueError("The source checkout changed outside the prepared FPS candidate.")
        expected_artifact = {key: value for key, value in setup.inputs["artifact"].items()
                             if key != "native_support"}
        if artifact_identity(setup.artifact) != expected_artifact:
            raise ValueError("The prepared FPS build artifact changed.")
        if case == MIXED_BROWSER and (
            artifact_identity(self.setups[MIXED_NATIVE].artifact) != setup.inputs["artifact"]["native_support"]
        ):
            raise ValueError("The native Mixed Load support artifact changed.")
        workload = setup.inputs["workload"]
        if setup.adf is not None and workload["adf_sha256"] != execution.sha256(setup.adf):
            raise ValueError("The prepared FPS ADF changed.")
        if case.group == "game" and workload["rom_sha256"] != execution.sha256(self.settings.kickstart_rom):
            raise ValueError("The authorized FPS Kickstart image changed.")

    def native_measurement(self, case, setup):
        if case.group == "game":
            floppy_case = case.suite == selection.FLOPPY_FPS
            directory = setup.disposable.parent / "game" if floppy_case else self.directory / case.id
            env = {"AMIGA_GAME_FPS_PEAK": "1"}
            if floppy_case:
                env["AMIGA_FLOPPY_FPS"] = case.workload
            try:
                return execution.native_game(
                    str(setup.artifact), directory, self.settings.kickstart_rom,
                    adf=setup.disposable if floppy_case else setup.adf, extra_env=env,
                )
            finally:
                log = directory / "application.log"
                if log.is_file():
                    pattern = execution.private_path_pattern(self.settings, self.directory, REPO_ROOT)
                    log.write_text(execution.redact_paths(
                        log.read_text(encoding="utf-8", errors="replace"), pattern,
                    ), encoding="utf-8")
        arguments = [case.workload, "--peak"] if case.suite == selection.FLOPPY_FPS else ["peak"]
        return json.loads(execution.command(
            [str(setup.artifact), *arguments], timeout=execution.SAMPLE_TIMEOUT, windows_process_tree=True,
        ))

    def browser_measurement(self, case, setup):
        from playwright.sync_api import sync_playwright

        game = case.group == "game"
        floppy_case = case.suite == selection.FLOPPY_FPS
        executable = self.settings.browser_executable
        with execution.distribution_server()(setup.artifact) as url, sync_playwright() as playwright:
            if game and floppy_case:
                raw, version, device_scale = floppy.browser_window.browser_floppy_game(
                    url, playwright.chromium, executable, self.settings.kickstart_rom,
                    setup.disposable, case.workload, peak=True,
                )
                raw["browser_device_scale_factor"] = device_scale
            else:
                with execution.chromium(playwright, executable, headless=not game) as browser:
                    version = browser.version
                    if game:
                        raw = mixed.browser_window.browser_game(
                            url, browser, self.settings.kickstart_bytes, setup.adf, peak=True,
                        )
                    elif floppy_case:
                        stem = execution.WEB_FLOPPY.module
                        raw = execution.browser_bench(
                            url, browser, "floppy_worker.js",
                            inputs={"moduleUrl": f"{stem}.js", "wasmUrl": f"{stem}_bg.wasm",
                                    "workload": case.workload, "peak": True},
                        )
                    else:
                        raw = execution.browser_bench(url, browser, "mixed_load_fps_worker.js?peak")
        raw["browser_version"] = version
        return raw

    def observe(self, case, result):
        self.verify_inputs(case)
        setup = self.setups[case]
        if setup.disposable is not None and execution.sha256(setup.disposable) != setup.inputs["workload"]["adf_sha256"]:
            raise ValueError("The disposable Game ADF changed before launch.")
        measure = self.native_measurement if case.platform == "native" else self.browser_measurement
        result["raw"] = raw = measure(case, setup)
        if (setup.disposable is not None and isinstance(raw, dict)
                and not raw.get("error") and not raw.get("interruption")):
            saved_adf = setup.disposable
            if case.platform == "native":
                original_digest = setup.inputs["workload"]["adf_sha256"]
                if execution.sha256(setup.disposable) != original_digest:
                    raise ValueError("The original floppy Game media changed during the sample.")
                saved_adf = floppy.managed_game_disk(raw, setup.disposable.parent / "game")
                if case.workload == "read" and execution.sha256(saved_adf) != original_digest:
                    raise ValueError("The managed read workload disk changed during the sample.")
            if case.workload == "write":
                raw["external_adf"] = final_workload.disk_observations(saved_adf.read_bytes())
        self.verify_inputs(case)

    def validate(self, case, result):
        raw = result["raw"]
        setup = self.setups[case]
        pristine = setup.adf.read_bytes() if setup.adf is not None and case.workload == "write" else None
        peak, runtime = final_workload.validate(case, raw, pristine)
        if case.platform == "browser":
            if raw.get("browser_version") != setup.inputs["browser"]["version"]:
                raise ValueError("The browser version changed after FPS preparation.")
            if case.suite == selection.FLOPPY_FPS and case.group == "game":
                scale = raw.get("browser_device_scale_factor")
                if not execution.positive_number(scale):
                    raise ValueError("Missing browser Game device scale.")
                runtime["browser_device_scale_factor"] = scale
        if case == MIXED_BROWSER:
            support = self.native_evidence or result.get("native_support")
            if (not isinstance(support, dict) or support.get("case_id") != MIXED_NATIVE.id
                    or support.get("inputs") != self.evidence_inputs(MIXED_NATIVE)
                    or not valid_source(support.get("source"))):
                raise ValueError("Missing compatible native Mixed Load support evidence.")
            final_workload.validate(MIXED_NATIVE, support["raw"])
            final_workload.verify_matching_work(support["raw"], raw)
            result["native_support"] = deepcopy(support)
        result.update(peak=peak, runtime=runtime)
        if case == MIXED_NATIVE:
            self.native_evidence = {
                key: deepcopy(result[key]) for key in ("case_id", "inputs", "source", "raw", "peak")
            }
        if case not in self.selected or self.references is None:
            result.update(verdict="measured", reason=None)
        else:
            final_reference.compare(case.id, result, self.references.get(case.id), self.reference_digest)

    def empty_result(self, case):
        return {
            "case_id": case.id, "inputs": self.evidence_inputs(case), "source": self.source,
            "raw": None, "peak": None, "runtime": None, "reference": None,
        }

    def run_case(self, case):
        result = self.empty_result(case)
        try:
            if case == MIXED_BROWSER and MIXED_NATIVE not in self.selected:
                supporting = self.empty_result(MIXED_NATIVE)
                self.observe(MIXED_NATIVE, supporting)
                self.validate(MIXED_NATIVE, supporting)
            self.observe(case, result)
            self.validate(case, result)
        except Exception as error:
            self.record_error(result, error)
        return result

    def compare_case(self, case, prior_evidence):
        result = self.empty_result(case)
        try:
            self.verify_inputs(case)
            if (not isinstance(prior_evidence, dict) or prior_evidence.get("case_id") != case.id
                    or prior_evidence.get("inputs") != result["inputs"]
                    or not valid_source(prior_evidence.get("source"))):
                raise ValueError("The saved FPS evidence does not match the prepared case inputs.")
            result.update(source=prior_evidence["source"], raw=deepcopy(prior_evidence["raw"]))
            if "native_support" in prior_evidence:
                result["native_support"] = deepcopy(prior_evidence["native_support"])
            self.validate(case, result)
        except Exception as error:
            self.record_error(result, error)
        return result

    def record_error(self, result, error):
        pattern = execution.private_path_pattern(self.settings, self.directory, REPO_ROOT)
        result.update(verdict="interrupted" if isinstance(error, InterruptedError) else "failed",
                      reason=execution.redact_paths(str(error) or type(error).__name__, pattern))
        execution.redact_diagnostics(result, pattern)


def valid_source(source):
    return (isinstance(source, dict) and isinstance(source.get("revision"), str)
            and len(source["revision"]) == 40 and isinstance(source.get("worktree_sha256"), str)
            and len(source["worktree_sha256"]) == 64 and type(source.get("dirty")) is bool)


def prepare(directory, cases, *, calibration=False, run_directory=None):
    """Build and check all selected FPS inputs before any performance timing."""
    cases = tuple(cases)
    if not cases or len(set(cases)) != len(cases) or any(case not in selection.CASES for case in cases):
        raise ValueError("FPS preparation requires distinct registered cases.")
    references, reference_digest = (None, None) if calibration else final_reference.load(REFERENCE)
    required = ((MIXED_NATIVE, *(case for case in cases if case != MIXED_NATIVE))
                if MIXED_BROWSER in cases else cases)
    directory = Path(directory).resolve()
    run_directory = directory if run_directory is None else Path(run_directory).resolve()
    if REPO_ROOT.is_relative_to(run_directory) or not directory.is_relative_to(run_directory):
        raise ValueError("The FPS result directory is outside the performance run directory.")
    source = execution.source_identity(excluded_dirs=(run_directory,))
    settings = execution.load_settings(REPO_ROOT, game=any(case.group == "game" for case in required))
    try:
        return prepare_cases(directory, run_directory, cases, required, source, settings, references, reference_digest)
    except Exception as error:
        pattern = execution.private_path_pattern(settings, Path(directory), REPO_ROOT)
        raise ValueError(execution.redact_paths(str(error) or type(error).__name__, pattern)) from None


def prepare_cases(directory, run_directory, cases, required, source, settings, references, reference_digest):
    directory.mkdir(parents=True, exist_ok=True)
    platforms = {case.platform for case in required}
    build = {platform: (floppy.wasm_build_settings() if platform == "browser" else execution.build_settings())
             for platform in sorted(platforms)}
    if any(settings.get("local_overrides") for settings in build.values()):
        raise ValueError(execution.LOCAL_OVERRIDES_REASON)
    if any(case.group == "game" for case in required):
        game_desktop()
    fullscreen = any(case.suite == selection.FLOPPY_FPS and case.platform == "browser"
                     and case.group == "game" for case in required)
    browser_settings = {
        group: browser_preflight(settings.browser_executable, headless=group == "engine",
                                 fullscreen=fullscreen and group == "game")
        for group in ("engine", "game")
        if any(case.platform == "browser" and case.group == group for case in required)
    }
    artifacts = execution.Artifacts(directory)
    setups = {}
    for case in required:
        game = case.group == "game"
        adf, workload, sampling = case_workload(case, build[case.platform], settings)
        inputs = {
            "platform": case.platform, "launch_mode": launch_mode(case),
            "build": {**build[case.platform], "features": [execution.GAME_FEATURE] if game else []},
            "workload": workload, "sampling": sampling, "protocol": dict(field_trace.PROTOCOL),
        }
        if case.platform == "browser":
            artifact, _ = artifacts.web(web_target(case))
            inputs["browser"] = browser_settings[case.group]
        elif game:
            artifact = artifacts.get("native-game", execution.build_game)
        else:
            artifact = artifacts.get(case.suite, lambda: native_engine(case))
        inputs["artifact"] = artifacts.get(("identity", artifact), lambda: artifact_identity(artifact))
        if case == MIXED_BROWSER:
            inputs["native_support"] = final_reference.compatibility(setups[MIXED_NATIVE].inputs)
            inputs["artifact"] = {
                **inputs["artifact"], "native_support": setups[MIXED_NATIVE].inputs["artifact"],
            }
        disposable = floppy.disposable_adf(directory, case.id, adf) if game and case.suite == selection.FLOPPY_FPS else None
        if disposable is not None:
            with disposable.open("r+b"):
                pass
        if references is not None and case in cases:
            final_reference.validate(case.id, references.get(case.id), inputs)
        setups[case] = CaseSetup(artifact, adf, disposable, inputs)
    if execution.source_identity(excluded_dirs=(run_directory,)) != source:
        raise ValueError("The source checkout changed during FPS preparation.")
    return Prepared(directory, source, settings, setups, cases, references, reference_digest,
                    run_directory=run_directory)

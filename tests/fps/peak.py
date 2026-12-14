"""Prepare and run the FPS cases using the completed-field peak protocol."""

from contextlib import contextmanager
from copy import deepcopy
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile

from tools.repository import REPO_ROOT
from performance_evidence import source_identity

from . import execution, field_trace, observations, reference, selection
from .floppy_fps import suite as floppy
from .mixed_load_fps import suite as mixed
from .floppy_fps.browser import engine as floppy_browser_engine, game as floppy_browser_game
from .floppy_fps.native import engine as floppy_native_engine, game as floppy_native_game
from .mixed_load_fps.browser import engine as mixed_browser_engine, game as mixed_browser_game
from .mixed_load_fps.native import engine as mixed_native_engine, game as mixed_native_game

REFERENCE_PATHS = {
    selection.FLOPPY_FPS: REPO_ROOT / "benchmarks/floppy_fps_reference.json",
    selection.MIXED_LOAD_FPS: REPO_ROOT / "benchmarks/mixed_load_fps_reference.json",
}
MIXED_NATIVE = selection.MIXED_LOAD_FPS_CASES[0]
MIXED_BROWSER = selection.MIXED_LOAD_FPS_CASES[2]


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
    return execution.WEB_MIXED_LOAD_FPS if case.suite == selection.MIXED_LOAD_FPS else execution.WEB_FLOPPY


def artifact_identity(path):
    if path.is_file():
        return {"sha256": execution.sha256(path)}
    files = sorted(file for file in path.rglob("*") if file.is_file())
    if not files:
        raise ValueError("The served FPS distribution is empty.")
    return {"files": {file.relative_to(path).as_posix(): execution.sha256(file) for file in files}}


def case_workload(case, settings):
    game = case.group == "game"
    if case.suite == selection.FLOPPY_FPS:
        adf, workload = floppy.case_inputs(case.id)
        sampling = {"settling_seconds": floppy.SETTLING_SECONDS,
                    "boundary_tolerance_seconds": floppy.BOUNDARY_TOLERANCE_SECONDS}
    else:
        adf = mixed.ADF if game else None
        boot_mode = "direct-chip-ram"
        if game:
            boot_mode = execution.NATIVE_LIBRARY_BOOT_MODE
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
        workload["rom_sha256"] = hashlib.sha256(settings.kickstart_bytes).hexdigest()
        sampling["speed"] = mixed.GAME_SPEED
        if case.platform == "browser":
            workload.update(boot_mode=execution.BROWSER_PACKAGE_BOOT_MODE, game_id=case.id.lower(),
                            df0=execution.BROWSER_DF0_ID, storage=execution.BROWSER_DISK_STORAGE)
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
    def __init__(self, directory, source, settings, setups, cases, references, reference_digests, *,
                 run_directory=None, setup_errors=None, reference_errors=None, training=None):
        self.directory = directory
        self.run_directory = run_directory or directory
        self.source = source
        self.settings = settings
        self.setups = setups
        self.selected = set(cases)
        self.references = references
        self.reference_digests = reference_digests
        self.setup_errors = setup_errors or {}
        self.reference_errors = reference_errors or {}
        self.training = training
        self.native_evidence = None

    def evidence_inputs(self, case):
        setup = self.setups.get(case)
        return deepcopy(setup.inputs) if setup is not None else None

    def verify_inputs(self, case):
        setup = self.setups[case]
        if source_identity(excluded_dirs=(self.run_directory,)) != self.source:
            raise ValueError("The source checkout changed outside the prepared FPS candidate.")
        expected_artifact = {key: value for key, value in setup.inputs["artifact"].items()
                             if key != "native_support"}
        current_artifact = artifact_identity(setup.artifact)
        if expected_artifact.get("pgo") is not None:
            expected_artifact = {"sha256": expected_artifact["sha256"]}
        if current_artifact != expected_artifact:
            raise ValueError("The prepared FPS build artifact changed.")
        if case == MIXED_BROWSER and (
            execution.sha256(self.setups[MIXED_NATIVE].artifact)
            != setup.inputs["artifact"]["native_support"]["sha256"]
        ):
            raise ValueError("The native Mixed Load support artifact changed.")
        workload = setup.inputs["workload"]
        if setup.adf is not None and workload["adf_sha256"] != execution.sha256(setup.adf):
            raise ValueError("The prepared FPS ADF changed.")
        if case.group == "game" and workload["rom_sha256"] != execution.sha256(self.settings.kickstart_rom):
            raise ValueError("The authorized FPS Kickstart image changed.")

    @contextmanager
    def private_rom(self):
        with tempfile.TemporaryDirectory(dir=self.directory, prefix="boot-") as temporary:
            rom = Path(temporary) / "kickstart.rom"
            rom.write_bytes(self.settings.kickstart_bytes)
            yield rom

    def native_measurement(self, case, setup):
        environment = self.training.environment(case.id, "measure") if self.training is not None else None
        if case.group == "game":
            floppy_case = case.suite == selection.FLOPPY_FPS
            directory = setup.disposable.parent / "game" if floppy_case else self.directory / case.id
            try:
                with self.private_rom() as rom:
                    if floppy_case:
                        return floppy_native_game.measure(setup.artifact, setup.disposable, rom, case.workload,
                                                          environment=environment)
                    return mixed_native_game.measure(setup.artifact, directory, rom, setup.adf,
                                                     environment=environment)
            finally:
                log = directory / "application.log"
                if log.is_file():
                    pattern = execution.private_path_pattern(self.settings, self.directory, REPO_ROOT)
                    log.write_text(execution.redact_paths(
                        log.read_text(encoding="utf-8", errors="replace"), pattern,
                    ), encoding="utf-8")
        if case.suite == selection.FLOPPY_FPS:
            return floppy_native_engine.measure(setup.artifact, case.workload, env=environment)
        return mixed_native_engine.measure(setup.artifact, env=environment)

    def browser_measurement(self, case, setup):
        from playwright.sync_api import sync_playwright

        game = case.group == "game"
        floppy_case = case.suite == selection.FLOPPY_FPS
        executable = self.settings.browser_executable
        with execution.distribution_server()(setup.artifact) as url, sync_playwright() as playwright:
            if game and floppy_case:
                raw, version = floppy_browser_game.browser_floppy_game(
                    url, playwright.chromium, executable, self.directory,
                    case.id.lower(), case.workload, setup.adf.read_bytes(),
                )
            else:
                with execution.chromium(playwright, executable, headless=not game) as browser:
                    version = browser.version
                    if game:
                        raw = mixed_browser_game.browser_game(url, browser, case.id.lower())
                    elif floppy_case:
                        raw = floppy_browser_engine.measure(url, browser, case.workload)
                    else:
                        raw = mixed_browser_engine.measure(url, browser)
        raw["browser_version"] = version
        return raw

    def observe(self, case, result):
        self.verify_inputs(case)
        setup = self.setups[case]
        if setup.disposable is not None and execution.sha256(setup.disposable) != setup.inputs["workload"]["adf_sha256"]:
            raise ValueError("The disposable Game ADF changed before launch.")
        measure = self.native_measurement if case.platform == "native" else self.browser_measurement
        raw = measure(case, setup)
        result["raw"] = json_observation(raw)
        if (setup.disposable is not None and isinstance(raw, dict)
                and not raw.get("error") and not raw.get("interruption")):
            original_digest = setup.inputs["workload"]["adf_sha256"]
            if execution.sha256(setup.disposable) != original_digest:
                raise ValueError("The original floppy Game media changed during the sample.")
            saved_adf = floppy.managed_game_disk(raw, setup.disposable.parent / "game")
            if case.workload == "read" and execution.sha256(saved_adf) != original_digest:
                raise ValueError("The managed read workload disk changed during the sample.")
            if case.workload == "write":
                raw["external_adf"] = observations.disk_observations(saved_adf.read_bytes())
        self.verify_inputs(case)

    def validate(self, case, result):
        raw = result["raw"]
        setup = self.setups[case]
        verify_disk = case.workload == "write" or (
            case.platform == "browser" and case.group == "game" and case.workload == "read"
        )
        pristine = setup.adf.read_bytes() if setup.adf is not None and verify_disk else None
        peak, runtime = observations.validate(case, raw, pristine)
        if case.platform == "browser":
            if raw.get("browser_version") != setup.inputs["browser"]["version"]:
                raise ValueError("The browser version changed after FPS preparation.")
            if case.group == "game":
                observations.validate_package(case, raw, setup.inputs["workload"])
                scale = raw.get("browser_device_scale_factor")
                if not execution.positive_number(scale):
                    raise ValueError("Missing browser Game device scale.")
                runtime["browser_device_scale_factor"] = scale
        if case == MIXED_BROWSER:
            support = result.get("native_support")
            if (not isinstance(support, dict) or support.get("case_id") != MIXED_NATIVE.id
                    or support.get("inputs") != self.evidence_inputs(MIXED_NATIVE)
                    or not valid_source(support.get("source"))):
                raise ValueError("Missing compatible native Mixed Load support evidence.")
            observations.validate(MIXED_NATIVE, support["raw"])
            observations.verify_matching_work(support["raw"], raw)
            result["native_support"] = deepcopy(support)
        result.update(peak=peak, runtime=runtime)
        if case == MIXED_NATIVE:
            self.native_evidence = {
                key: deepcopy(result[key]) for key in ("case_id", "inputs", "source", "raw", "peak")
            }
        if self.setups[case].inputs.get("build", {}).get("local_overrides"):
            result.update(verdict="unverified", reason=execution.LOCAL_OVERRIDES_REASON)
        elif case not in self.selected or self.references is None:
            result.update(verdict="measured", reason=None)
        elif case.suite in self.reference_errors:
            result.update(verdict="unverified", reason=self.reference_errors[case.suite])
        else:
            reference.compare(case.id, result, self.references.get(case.id), self.reference_digests[case.suite])

    def empty_result(self, case):
        return {
            "case_id": case.id, "inputs": self.evidence_inputs(case), "source": self.source,
            "raw": None, "peak": None, "runtime": None, "reference": None,
        }

    def run_case(self, case):
        result = self.empty_result(case)
        if case in self.setup_errors:
            return self.unavailable(case, result)
        try:
            if case == MIXED_BROWSER and MIXED_NATIVE not in self.selected:
                supporting = self.empty_result(MIXED_NATIVE)
                self.observe(MIXED_NATIVE, supporting)
                self.validate(MIXED_NATIVE, supporting)
            self.observe(case, result)
            if case == MIXED_BROWSER and self.native_evidence is not None:
                result["native_support"] = self.native_evidence
            self.validate(case, result)
        except Exception as error:
            self.record_error(result, error)
        return result

    def compare_case(self, case, prior_evidence):
        result = self.empty_result(case)
        if case in self.setup_errors:
            return self.unavailable(case, result)
        try:
            self.verify_inputs(case)
            if (not isinstance(prior_evidence, dict) or prior_evidence.get("case_id") != case.id
                    or prior_evidence.get("inputs") != result["inputs"]
                    or not valid_source(prior_evidence.get("source"))):
                raise ValueError("The saved FPS evidence does not match the prepared case inputs.")
            result.update(source=prior_evidence["source"], raw=json_observation(deepcopy(prior_evidence["raw"])))
            if "native_support" in prior_evidence:
                result["native_support"] = json_observation(deepcopy(prior_evidence["native_support"]))
            self.validate(case, result)
        except Exception as error:
            self.record_error(result, error)
            if isinstance(error, field_trace.InsufficientFieldTrace):
                result["observations_unavailable"] = True
        return result

    def unavailable(self, case, result):
        result.update(verdict="unverified", reason=self.setup_errors[case])
        return result

    def record_error(self, result, error):
        pattern = execution.private_path_pattern(self.settings, self.directory, REPO_ROOT)
        result.update(verdict="unverified" if isinstance(error, InterruptedError) else "failed",
                      reason=execution.redact_paths(str(error) or type(error).__name__, pattern))
        execution.redact_diagnostics(result, pattern)


def valid_source(source):
    return (isinstance(source, dict) and isinstance(source.get("revision"), str)
            and len(source["revision"]) == 40 and isinstance(source.get("worktree_sha256"), str)
            and len(source["worktree_sha256"]) == 64 and type(source.get("dirty")) is bool)


def json_observation(observation):
    try:
        json.dumps(observation, allow_nan=False)
    except (TypeError, ValueError) as error:
        raise ValueError(f"The FPS observation cannot be saved as JSON. {error}") from None
    return observation


def load_references(cases):
    references, digests, errors = {}, {}, {}
    for suite in dict.fromkeys(case.suite for case in cases):
        path = REFERENCE_PATHS[suite]
        try:
            records, digest = reference.load(path)
            expected = {case.id for case in selection.CASES if case.suite == suite}
            if set(records) - expected:
                raise ValueError(f"The {suite} peak FPS reference contains unknown cases.")
            references.update(records)
            digests[suite] = digest
        except (OSError, ValueError) as error:
            detail = str(error).replace(str(path), path.name)
            errors[suite] = f"{path.name}: {detail}"
    return references, digests, errors


def prepare(directory, cases, *, calibration=False, run_directory=None, provisional_profiles=None, training=None):
    """Build and check all selected FPS inputs before any performance timing."""
    cases = tuple(cases)
    if not cases or len(set(cases)) != len(cases) or any(case not in selection.CASES for case in cases):
        raise ValueError("FPS preparation requires distinct registered cases.")
    if training is not None and (not calibration or provisional_profiles is not None
                                 or any(case.platform != "native" for case in cases)):
        raise ValueError("FPS training requires native calibration cases and a dedicated instrumented build.")
    references, reference_digests, reference_errors = (None, {}, {}) if calibration else load_references(cases)
    required = ((MIXED_NATIVE, *(case for case in cases if case != MIXED_NATIVE))
                if MIXED_BROWSER in cases else cases)
    directory = Path(directory).resolve()
    run_directory = directory if run_directory is None else Path(run_directory).resolve()
    if REPO_ROOT.is_relative_to(run_directory) or not directory.is_relative_to(run_directory):
        raise ValueError("The FPS result directory is outside the performance run directory.")
    source = source_identity(excluded_dirs=(run_directory,))
    directory.mkdir(parents=True, exist_ok=True)
    artifacts = execution.Artifacts(directory)
    setups, setup_errors = {}, {}
    rom_path = REPO_ROOT / execution.KICKSTART_PATH
    rom_bytes = browser_executable = None
    for case in required:
        try:
            if case == MIXED_BROWSER and MIXED_NATIVE in setup_errors:
                raise ValueError(f"Native Mixed Load support is unavailable. {setup_errors[MIXED_NATIVE]}")
            if case.group == "game":
                rom_bytes = artifacts.get("rom", lambda: execution.read_kickstart(REPO_ROOT))
                artifacts.get("desktop", game_desktop)
            if case.platform == "browser":
                browser_executable = artifacts.get("browser-executable", lambda: execution.optional_path(execution.BROWSER_ENV))
            settings = execution.Settings(rom_path, browser_executable, rom_bytes)
            setups[case] = prepare_case(directory, case, settings, artifacts, setups.get(MIXED_NATIVE),
                                         provisional_profiles=provisional_profiles, training=training)
        except Exception as error:
            settings = execution.Settings(rom_path, browser_executable, rom_bytes)
            pattern = execution.private_path_pattern(settings, directory, REPO_ROOT)
            setup_errors[case] = execution.redact_paths(str(error) or type(error).__name__, pattern)
    if source_identity(excluded_dirs=(run_directory,)) != source:
        raise ValueError("The source checkout changed during FPS preparation.")
    settings = execution.Settings(rom_path, browser_executable, rom_bytes)
    return Prepared(directory, source, settings, setups, cases, references, reference_digests,
                    run_directory=run_directory, setup_errors=setup_errors, reference_errors=reference_errors,
                    training=training)


def prepare_case(directory, case, settings, artifacts, native_support, *, provisional_profiles, training):
    game = case.group == "game"
    browser = case.platform == "browser"
    floppy_case = case.suite == selection.FLOPPY_FPS
    adf, workload, sampling = case_workload(case, settings)
    build = artifacts.get(("build-settings", case.platform),
                          floppy.wasm_build_settings if browser else execution.build_settings)
    inputs = {
        "platform": case.platform, "launch_mode": launch_mode(case),
        "build": {**build, "features": [execution.GAME_FEATURE] if game else []},
        "workload": workload, "sampling": sampling, "protocol": dict(field_trace.PROTOCOL),
    }
    if browser:
        fullscreen = game and floppy_case
        inputs["browser"] = artifacts.get(("browser-preflight", case.group, fullscreen), lambda: browser_preflight(
            settings.browser_executable, headless=not game, fullscreen=fullscreen,
        ))
        if game:
            artifact = execution.build_browser_game(directory / case.id, case.id, adf,
                                                    settings.kickstart_bytes, writable=floppy_case)
            if fullscreen:
                inputs["browser"] = {**inputs["browser"], "viewport": execution.FLOPPY_VIEWPORT,
                                     "device_scale_factor": execution.FLOPPY_DEVICE_SCALE}
        else:
            artifact, _ = artifacts.web(web_target(case))
        inputs["artifact"] = artifacts.get(("identity", artifact), lambda: artifact_identity(artifact))
    else:
        engine = floppy_native_engine if floppy_case else mixed_native_engine
        builder = execution.build_game if game else engine.build_example
        artifact, inputs["artifact"] = artifacts.get("native-game" if game else case.suite, lambda: builder(
            provisional_profiles=provisional_profiles, training=training,
        ))
    if case == MIXED_BROWSER:
        # The support trace checks guest work. Only the Wasm trace is compared for FPS.
        inputs["native_support"] = reference.compatibility(native_support.inputs, timed=False)
        inputs["artifact"] = {**inputs["artifact"], "native_support": native_support.inputs["artifact"]}
    disposable = floppy.disposable_adf(directory, case.id, adf) if game and floppy_case and not browser else None
    if disposable is not None:
        with disposable.open("r+b"):
            pass
    return CaseSetup(artifact, adf, disposable, inputs)

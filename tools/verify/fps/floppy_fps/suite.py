"""Run and compare floppy FPS cases on native and browser platforms."""

import json
from pathlib import Path
import sys
import tempfile
import time

from kickstart_fixture import KICKSTART_PATH, read_kickstart
from repository import REPO_ROOT

from ..execution import (
    Artifacts, BROWSER_ENV, GAME_FEATURE, LOCAL_OVERRIDES_REASON, NATIVE_LIBRARY_BOOT_MODE,
    Settings, build_game, build_settings, optional_path, positive_number, private_path_pattern, publish_report,
    redact_diagnostics, sha256, source_identity,
)
from ..selection import FLOPPY_FPS, FLOPPY_FPS_CASES, select_cases
from .browser import window as browser_window, windowless as browser_windowless
from .native import window as native_window, windowless as native_windowless

FIXTURES = REPO_ROOT / "tests/fps/floppy_fps/fixtures"
REFERENCE = REPO_ROOT / "benchmarks/floppy_fps_reference.json"
BROWSER_REFERENCE = REPO_ROOT / "benchmarks/floppy_fps_browser_reference.json"
TEMP_ROOT = REPO_ROOT / ".agent/tmp/floppy-fps"
SCHEMA = 1
CASES = {case.id: case for case in FLOPPY_FPS_CASES}
SCOPES = {scope: tuple(case.id for case in select_cases(FLOPPY_FPS, selector, "native"))
          for scope, selector in (("all", None), ("commit", "engine"), ("milestone", "game"))}
SCOPES.update({case.id: (case.id,) for case in FLOPPY_FPS_CASES if case.platform == "native"})
IDLE_WORKLOADS = ("inserted_stopped", "inserted_spinning", "ejected_spinning")
SECTOR_BYTES = 512
SCRATCH_OFFSET = 21 * SECTOR_BYTES
WRITE_PATTERN = bytes((index & 255) ^ 0xA5 for index in range(SECTOR_BYTES))
GAME_CAP = 190
REFERENCE_TOLERANCE = 0.05
SETTLING_SECONDS = 1
SAMPLE_SECONDS = 4
BOUNDARY_TOLERANCE_SECONDS = 0.25


def reference_data(path):
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return {}
    if not isinstance(data, dict) or data.get("schema") != SCHEMA or not isinstance(data.get("cases"), dict):
        raise ValueError("Invalid floppy FPS reference format")
    return data["cases"]


def check_game_write(saved_adf, source):
    content = saved_adf.read_bytes()
    old = source.read_bytes()
    end = SCRATCH_OFFSET + SECTOR_BYTES
    if old[SCRATCH_OFFSET:end] == WRITE_PATTERN or content[SCRATCH_OFFSET:end] != WRITE_PATTERN:
        raise ValueError("The saved Game ADF did not receive all 512 expected scratch bytes")
    if len(content) != len(old) or content[:SCRATCH_OFFSET] != old[:SCRATCH_OFFSET] or content[end:] != old[end:]:
        raise ValueError("Game changed bytes outside the floppy scratch sector")


def validate_sample(case, raw, *, sample_seconds=SAMPLE_SECONDS, peak_fps=None):
    definition = CASES[case]
    name, game = definition.workload, definition.group == "game"
    if error := raw.get("error"):
        raise ValueError(error)
    sample = raw["sample"]
    midpoint_time, elapsed = sample["midpoint_seconds"], sample["seconds"]
    midpoint = sample_seconds / 2
    if (not positive_number(midpoint_time) or not positive_number(elapsed)
            or not midpoint <= midpoint_time <= midpoint + BOUNDARY_TOLERANCE_SECONDS
            or not sample_seconds <= elapsed <= sample_seconds + BOUNDARY_TOLERANCE_SECONDS):
        raise ValueError("The sample is missing a timely start, midpoint or end")
    points = [sample[key] for key in ("start", "midpoint", "end")]
    fields = [point["field"] for point in points]
    if not all(type(count) is int and count >= 0 for count in fields) or not fields[0] < fields[1] < fields[2]:
        raise ValueError("Completed PAL fields did not advance in both halves")
    count = fields[2] - fields[0]
    fps = count / elapsed
    if sample["fields"] != count or sample["fps"] != fps:
        raise ValueError("The recorded field count or FPS does not match the sample")
    guests = [point["guest"] for point in points]
    if any(guest["fault"] != 0 for guest in guests):
        raise ValueError("The floppy guest recorded a fault")
    transfers = [guest["transfers"] for guest in guests]
    if name in IDLE_WORKLOADS:
        if transfers != [0, 0, 0]:
            raise ValueError("An idle drive case performed guest transfers")
        for boundary in ("state_at_start", "state_at_end"):
            state = raw[boundary]
            expected_ready = name == "inserted_spinning"
            ejected = name == "ejected_spinning"
            stopped = name == "inserted_stopped"
            if (state["inserted"] is not (not ejected) or state["ready"] is not expected_ready
                    or state["motor_on"] is not (not stopped) or state["disk_dma_disabled"] is not True
                    or (state["angle_start"] == state["angle_end"]) is not stopped
                    or ejected and (state["index_high"] is not True or state["data_high"] is not True)):
                raise ValueError(f"Incorrect DF0 state at {boundary}")
    else:
        marker = 0x4651 if name == "read" else 0x4652
        if (not all(point["ready"] is True and guest["marker"] == marker
                    for point, guest in zip(points, guests))
                or not 0 < transfers[0] < transfers[1] < transfers[2]):
            raise ValueError("The requested transfer workload did not advance in both halves")
        if game:
            checked_fps = fps if peak_fps is None else peak_fps
            if checked_fps >= GAME_CAP:
                raise ValueError(f"Game reached {checked_fps:.3f} FPS, too close to the 4× PAL playback limit")
            if (raw["fullscreen"] is not True or raw["workload"] != name
                    or not positive_number(raw["scene_field"]) or not raw["renderer"]
                    or not raw["display"]):
                raise ValueError("Game did not confirm the requested fullscreen workload and scene")
            if name == "write" and raw["write_flushed"] is not True:
                raise ValueError("Game did not confirm completed write publication")
        elif name == "write" and raw["writeback"]["scratch_matches"] is not True:
            raise ValueError("The windowless write did not publish the expected scratch sector")
    return fps


def compare(row, reference):
    fps = row["fps"]
    compatibility = row["compatibility"]
    if compatibility.get("build", {}).get("local_overrides"):
        row.update(verdict="unverified", reason=LOCAL_OVERRIDES_REASON)
    elif reference is None:
        row.update(verdict="unverified", reason="No approved FPS reference for this case.")
    elif (not isinstance(reference, dict) or not positive_number(reference.get("reference_fps"))
          or reference.get("compatibility") != compatibility):
        row.update(verdict="unverified", reason="The approved FPS reference is incompatible.")
    else:
        baseline = reference["reference_fps"]
        minimum = baseline * (1 - REFERENCE_TOLERANCE)
        maximum = baseline * (1 + REFERENCE_TOLERANCE)
        row.update(reference_fps=baseline, verdict="passed" if minimum <= fps <= maximum else "failed")
        if row["verdict"] == "failed":
            row["reason"] = f"Measured FPS differs by more than {REFERENCE_TOLERANCE:.0%} from the approved reference."


def case_inputs(case, build):
    definition = CASES[case]
    name, game = definition.workload, definition.group == "game"
    program = FIXTURES / f"{name}.bin"
    adf = FIXTURES / ("write.adf" if name == "write" else "read.adf")
    compatibility = {
        "workload": {
            "program_sha256": sha256(program),
            "adf_sha256": sha256(adf),
            "boot_mode": "direct-chip-ram",
            "model": "A500",
            "memory_mib": 1,
            "standard": "PAL",
        },
        "sampling": {
            "settling_seconds": SETTLING_SECONDS, "seconds": SAMPLE_SECONDS,
            "boundary_tolerance_seconds": BOUNDARY_TOLERANCE_SECONDS,
            "metric": "completed-emulated-fields",
        },
        "build": {**build, "features": [GAME_FEATURE] if game else []},
    }
    if game:
        compatibility["workload"]["boot_mode"] = (
            NATIVE_LIBRARY_BOOT_MODE if definition.platform == "native" else "manual-setup-df0"
        )
    return adf, compatibility


def disposable_adf(directory, case, adf):
    case_dir = directory / case
    case_dir.mkdir()
    disposable = case_dir / adf.name
    disposable.write_bytes(adf.read_bytes())
    return disposable


def record_observations(case, row, raw, *, rom=None, saved_adf=None, adf=None):
    if not isinstance(raw, dict):
        raise ValueError("The floppy runner did not report an observation object")
    row["observations"] = raw
    definition = CASES[case]
    name, game = definition.workload, definition.group == "game"
    if game:
        compatibility = row["compatibility"]
        compatibility["workload"]["rom_sha256"] = sha256(rom)
        compatibility["display"] = {
            "speed": 4, "renderer": raw.get("renderer"), "settings": raw.get("display"),
            "fullscreen": raw.get("fullscreen"),
        }
    row["fps"] = validate_sample(case, raw)
    if game and name == "write":
        check_game_write(saved_adf, adf)
        row["scratch_matches"] = True


def managed_game_disk(report, sample):
    if not isinstance(report, dict):
        raise ValueError("The floppy runner did not report an observation object")
    if report.get("error"):
        raise ValueError(report["error"])
    relative = report.get("managed_disk")
    if report.get("boot_mode") != NATIVE_LIBRARY_BOOT_MODE or not isinstance(relative, str):
        raise ValueError("Native floppy Game did not report its managed Library disk")
    path = Path(relative)
    if (path.is_absolute() or path.drive or ".." in path.parts
            or len(path.parts) != 4 or path.parts[0] != "library" or path.parts[2] != "disks"):
        raise ValueError("Native floppy Game reported a disk outside its managed Library")
    return sample / path


def case_for_platform(case, platform):
    definition = CASES.get(case)
    if definition is None:
        raise ValueError(f"Unknown Floppy FPS case {case!r}.")
    if definition.platform != platform:
        raise ValueError(f"Floppy FPS case {case} belongs to {definition.platform}, so it cannot run on {platform}.")
    return definition


def measure(case, row, directory, build, executable, rom):
    definition = case_for_platform(case, "native")
    name, game = definition.workload, definition.group == "game"
    adf, compatibility = case_inputs(case, build)
    row.update(compatibility=compatibility, artifact_sha256=sha256(executable))
    if game:
        disposable = disposable_adf(directory, case, adf)
        raw = native_window.measure(executable, disposable, rom, name)
        row["observations"] = raw
        managed = managed_game_disk(raw, disposable.parent / "game")
        original_digest = compatibility["workload"]["adf_sha256"]
        if sha256(adf) != original_digest or sha256(disposable) != original_digest:
            raise ValueError("The original floppy Game media changed during the sample")
        row["original_unchanged"] = True
        if name == "read" and sha256(managed) != original_digest:
            raise ValueError("The managed read workload disk changed during the sample")
        record_observations(case, row, raw, rom=rom, saved_adf=managed, adf=adf)
    else:
        raw = native_windowless.measure(executable, name)
        record_observations(case, row, raw)


def check_browser_file(raw, workload):
    file_observations = raw["browser_file"]
    if file_observations["permission"] != "granted":
        raise ValueError("The ADF file handle did not receive read and write permission")
    closed_writes = file_observations["exclusive_writes_closed"]
    if type(closed_writes) is not int or (closed_writes < 1 if workload == "write" else closed_writes != 0):
        raise ValueError("Browser Game did not report the expected exclusive ADF writer closes")


def measure_browser(case, row, directory, build, artifacts, executable, rom):
    definition = case_for_platform(case, "browser")
    from playwright.sync_api import sync_playwright

    name, game = definition.workload, definition.group == "game"
    adf, compatibility = case_inputs(case, build)
    compatibility["platform"] = "browser"
    row["compatibility"] = compatibility
    if game:
        disposable = disposable_adf(directory, case, adf)
        raw = browser_window.measure(
            row, artifacts, executable, rom, disposable, name, sync_playwright=sync_playwright,
        )
        if isinstance(raw, dict) and not raw.get("error"):
            row["observations"] = raw
            check_browser_file(raw, name)
        record_observations(case, row, raw, rom=rom, saved_adf=disposable, adf=adf)
    else:
        raw, compatibility["browser"], row["artifact_sha256"] = browser_windowless.browser_worker(
            artifacts, executable, name,
        )
        record_observations(case, row, raw)


def print_report(cases, *, platform=None):
    for case, row in cases.items():
        observed = row.get("observations", {})
        sample = observed.get("sample")
        if not isinstance(sample, dict):
            sample = {}
        fps = row.get("fps")
        # A failed writeback can still have a valid measurement window.
        timed = all(positive_number(sample.get(key)) for key in ("fps", "fields", "seconds"))
        if fps is None and timed:
            fps = sample["fps"]
        metric = (f"{fps:.3f} FPS from {sample['fields']} fields in {sample['seconds']:.6f}s"
                  if timed else "no valid sample")
        baseline = row.get("reference_fps")
        ref = f"{baseline:.3f} FPS" if baseline else "none"
        label = f"{case} / {platform}" if platform else case
        print(f"[INFO] {label} {row['workload']} {row['verdict']}, {metric}, reference {ref}")
        state = observed.get("state_at_end")
        if isinstance(state, dict) and {"inserted", "motor_on", "ready"} <= state.keys():
            media = "inserted" if state["inserted"] else "ejected"
            spindle = "turning" if state["motor_on"] else "stopped"
            ready = "active" if state["ready"] else "inactive"
            print(f"[INFO] DF0 media {media}, spindle {spindle}, READY {ready}")
        if reason := row.get("reason"):
            print(f"[INFO] {reason}")


def wasm_build_settings():
    directory = str(REPO_ROOT / "tools")
    if directory not in sys.path:
        sys.path.insert(0, directory)
    from web import WEB_ENVIRONMENT

    return {
        **build_settings(True),
        "rustflags": WEB_ENVIRONMENT["RUSTFLAGS"],
        "build_std": WEB_ENVIRONMENT["CARGO_UNSTABLE_BUILD_STD"],
    }


def measure_cases(selected, directory, source, *, platform="native", artifacts=None):
    if platform not in ("native", "browser"):
        raise ValueError(f"Unknown Floppy FPS platform {platform!r}.")
    definitions = {case: case_for_platform(case, platform) for case in selected}
    in_browser = platform == "browser"
    directory.mkdir(parents=True, exist_ok=True)
    if artifacts is None:
        artifacts = Artifacts(directory)
    cases = {case: {"workload": definition.workload, "verdict": "failed"}
             for case, definition in definitions.items()}
    original_rom = (REPO_ROOT / KICKSTART_PATH).resolve()
    rom = directory / original_rom.name
    executable = None
    reference_error = None
    try:
        references = reference_data(BROWSER_REFERENCE if in_browser else REFERENCE)
    except (OSError, ValueError):
        if not in_browser:
            raise
        reference_error = "The browser FPS reference file could not be read."
        references = {}
    for case, row in cases.items():
        started = time.monotonic()
        label = f"{case} / {platform}" if in_browser else case
        print(f"[INFO] Measuring {label} {row['workload']}", flush=True)
        game = definitions[case].group == "game"
        try:
            if in_browser:
                build = artifacts.get("build-wasm", wasm_build_settings)
                executable = artifacts.get("browser-executable", lambda: optional_path(BROWSER_ENV))
            else:
                build = artifacts.get("build-native", build_settings)
            if game and not rom.is_file():
                rom.write_bytes(artifacts.get("rom", lambda: read_kickstart(REPO_ROOT)))
            if in_browser:
                measure_browser(case, row, directory, build, artifacts, executable, rom)
            else:
                binary = (artifacts.get("desktop-game", build_game) if game
                          else artifacts.get("floppy-engine", native_windowless.build_example))
                measure(case, row, directory, build, binary, rom)
            compare(row, references.get(case))
            if reference_error:
                row["reason"] = reference_error
        except Exception as error:
            row.update(verdict="failed", reason=str(error))
        if in_browser:
            row["elapsed_seconds"] = time.monotonic() - started
    if source_identity() != source:
        for row in cases.values():
            row.update(verdict="failed", reason="The source checkout changed during the measurements.")
    path_pattern = private_path_pattern(Settings(original_rom, executable, None), directory)
    redact_diagnostics(cases, path_pattern)
    return cases


def run_measurement(directory, output, scope):
    source = source_identity()
    cases = measure_cases(SCOPES[scope], directory / "temporary", source)
    print_report(cases)
    passed = all(row["verdict"] == "passed" for row in cases.values())
    result = {"schema": SCHEMA, "scope": scope, "source": source, "cases": cases, "passed": passed}
    publish_report(result, output)
    print(f"[INFO] Floppy FPS report: {output}", flush=True)
    return 0 if passed else 1


def run(results_dir=None, *, scope="all"):
    try:
        TEMP_ROOT.mkdir(parents=True, exist_ok=True)
        report_dir = TEMP_ROOT if results_dir is None else Path(results_dir) / "floppy-fps"
        output = report_dir / ("result.json" if scope == "all" else f"{scope}.json")
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT, prefix="run-") as directory:
            return run_measurement(Path(directory), output, scope)
    except (OSError, RuntimeError, ValueError) as error:
        print(f"[ERROR] {error}", flush=True)
        return 1
    except KeyboardInterrupt:
        print("[ERROR] Floppy FPS interrupted.", flush=True)
        return 130

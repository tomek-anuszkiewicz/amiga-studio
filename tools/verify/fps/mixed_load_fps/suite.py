"""Measure and compare selected release Mixed Load FPS cases serially."""

from functools import partial
import json
from pathlib import Path
import statistics
import tempfile

from kickstart_fixture import KICKSTART_PATH
from repository import REPO_ROOT

from .. import execution
from ..execution import (
    BUILD_TIMEOUT, GAME_FEATURE, LOCAL_OVERRIDES_REASON, build_settings, command,
    positive_number, private_path_pattern, publish_report, redact_diagnostics,
    redact_paths, sha256, source_identity,
)
from ..selection import GROUPS, MIXED_LOAD_FPS, MIXED_LOAD_FPS_CASES, select_cases
from .browser import window as browser_window, windowless as browser_windowless
from .native import window as native_window, windowless as native_windowless

FIXTURES = REPO_ROOT / "tests/fps/mixed_load_fps/fixtures"
PROGRAM = FIXTURES / "program.bin"
ADF = FIXTURES / "mixed_load_fps.adf"
REFERENCE = REPO_ROOT / "benchmarks/mixed_load_fps_reference.json"
TEMP_ROOT = REPO_ROOT / ".agent/tmp/mixed-load-fps"
SCHEMA = 2
SERIES = 3
WARMUP = 32
FIELDS = 120
SECONDS = 10
GAME_SPEED = 4.0
GAME_CAP_WARNING_FPS = 190
CASES = {case.id: case.workload for case in MIXED_LOAD_FPS_CASES}
GAME_CASES = tuple(case.id for case in MIXED_LOAD_FPS_CASES if case.group == "game")
BROWSER_CASES = tuple(case.id for case in MIXED_LOAD_FPS_CASES if case.platform == "browser")
FPS_SCOPES = {scope: tuple(case.id for case in select_cases(MIXED_LOAD_FPS, None if scope == "all" else scope))
              for scope in ("all", *GROUPS)}
NATIVE_ENGINE_CASE = "MX-FPS-01"
BROWSER_ENGINE_CASE = "MX-FPS-03"
GAME_PROGRESS_COUNTERS = ("cck", "field_number", "fields", "work_loops")
GAME_PROGRESS_KEYS = ("boot_first", "guest_before", "guest_after")
NATIVE_GAME_INTERRUPTION_EVENTS = {
    "focus_lost": "window lost focus",
    "pointer_moved": "pointer moved",
    "pointer_button": "pointer button input arrived",
    "pointer_scroll": "pointer scroll input arrived",
    "keyboard_input": "keyboard input arrived",
    "touch_input": "touch input arrived",
    "window_input": "window input arrived",
}
NATIVE_GAME_INTERRUPTION_STAGES = {"guest_startup": "guest startup", "warmup": "warmup", "timing": "timing"}


def load_settings(scope="all"):
    return execution.load_settings(REPO_ROOT, game=scope != "engine")


def game_media_identity():
    try:
        adf_digest = sha256(ADF)
    except OSError:
        raise FileNotFoundError("The checked-in Mixed Load FPS ADF is unavailable.") from None
    return {"boot_mode": "manual-setup-df0", "adf_sha256": adf_digest}


def uncapped_samples(report):
    if (report.get("mode") != "bench" or report.get("standard") != "Pal"
            or report.get("warmup_fields") != WARMUP or report.get("fields_per_series") != FIELDS
            or report.get("emulated_ccks_per_series", 0) <= 0 or report.get("halted")):
        raise ValueError("Unexpected machine-loop workload or execution status")
    check_progress(report)
    return validate_samples([{"count": FIELDS, "seconds": seconds}
                             for seconds in report["series_seconds"]])


def check_progress(report):
    before, after = report["guest_before"], report["guest_after"]
    if (before["fault"] != 0 or after["fault"] != 0
            or before["fields"] >= after["fields"] or before["work_loops"] >= after["work_loops"]):
        raise ValueError("Guest counters failed to advance or guest fault flag is set")


def verify_matching_work(native, browser):
    keys = ("emulated_ccks_per_series", "guest_before", "guest_after", "height", "width", "pc")
    differences = [key for key in keys if native[key] != browser[key]]
    if differences:
        raise ValueError("Native and browser guest work differs in " + ", ".join(differences))


def validate_samples(samples):
    if len(samples) != SERIES:
        raise ValueError(f"Expected {SERIES} complete samples")
    result = []
    for sample in samples:
        count, seconds = sample["count"], sample["seconds"]
        if type(count) is not int or count < 0 or not positive_number(seconds):
            raise ValueError("Invalid sample count or duration")
        result.append({**sample, "fps": count / seconds})
    return result


def unsigned_64(value):
    return type(value) is int and 0 <= value < (1 << 64)


def check_game_observation(observation):
    if not isinstance(observation, dict) or any(
        not unsigned_64(observation.get(key))
        for key in (*GAME_PROGRESS_COUNTERS, "fault")
    ):
        raise ValueError("Incomplete Game boot or post-timing observation")
    if observation["fault"]:
        raise ValueError("Game guest fault flag is set")


def check_game_advances(before, after):
    if any(before[key] >= after[key] for key in GAME_PROGRESS_COUNTERS):
        raise ValueError("Game boot or post-timing counters failed to advance")


def game_sample(result, *, seconds_required=SECONDS):
    if result.get("error"):
        raise RuntimeError(result["error"])
    generation, sample = result.get("generation"), result.get("sample")
    if not unsigned_64(generation) or generation <= 1 or not isinstance(sample, dict):
        raise ValueError("Expected a fresh Game generation and a timed interval")
    warmup_start, start, end = (sample.get(key) for key in (
        "warmup_start_field", "start_field", "end_field",
    ))
    seconds = sample.get("seconds")
    if not all(unsigned_64(field) for field in (warmup_start, start, end)):
        raise ValueError("Expected completed-field boundary counts for the Game interval")
    if not positive_number(seconds) or seconds < seconds_required:
        raise ValueError(f"Expected a Game interval of at least {seconds_required} seconds")
    if sample.get("speed") != GAME_SPEED:
        raise ValueError("Expected the Game interval at 4x speed")

    observed = [result.get(key) for key in GAME_PROGRESS_KEYS]
    for observation in observed:
        check_game_observation(observation)
    for before, after in zip(observed, observed[1:]):
        check_game_advances(before, after)
    _, before, after = observed
    if not before["field_number"] <= warmup_start <= start <= end <= after["field_number"]:
        raise ValueError("Game field boundaries regressed or fall outside guest observations")
    if start - warmup_start < WARMUP:
        raise ValueError(f"Expected at least {WARMUP} completed Game fields before timing")
    count = end - start
    return {**sample, "count": count, "fps": count / seconds}


def record_game_sample(row, report):
    row.setdefault("raw", []).append(report)
    sample = game_sample(report)
    settings = {"renderer": report["renderer"], **report["display"]}
    row.setdefault("samples", []).append(sample)
    if row["compatibility"].setdefault("display", settings) != settings:
        raise ValueError("Game display settings differed between sessions")


def check_interrupted_game(report, event, stage):
    # Treat a reported timed interval as evidence even if it is marked interrupted.
    if report.get("sample") is not None:
        game_sample(report)
        raise ValueError("Interrupted Game returned a timed sample")
    observations = [report.get(key) for key in GAME_PROGRESS_KEYS]
    for observation in observations:
        if observation is not None:
            check_game_observation(observation)
    generation = report.get("generation")
    if event == "initial_focus_timeout" and stage == "initial_focus":
        if generation != 0 or any(item is not None for item in observations) or report.get("display") is not None:
            raise ValueError("Initial focus timeout contained evidence of a launched guest")
        return "initial focus deadline expired"
    if event not in NATIVE_GAME_INTERRUPTION_EVENTS or stage not in NATIVE_GAME_INTERRUPTION_STAGES:
        raise ValueError("Unrecognized native Game interruption")
    if not unsigned_64(generation) or generation <= 1:
        raise ValueError("Interrupted Game did not confirm a fresh generation")
    first, before, after = observations
    if (first is None) != (before is None) or (before is not None and after is None):
        raise ValueError("Incomplete interrupted Game boot observations")
    if stage != "guest_startup" and (before is None or report.get("display") is None):
        raise ValueError("Missing Game boot or display evidence for the interrupted measurement")
    if before is not None:
        check_game_advances(first, before)
        if stage == "timing":
            check_game_advances(before, after)
        elif any(before[key] > after[key] for key in GAME_PROGRESS_COUNTERS):
            raise ValueError("Interrupted Game guest counters went backwards")
    return f"{NATIVE_GAME_INTERRUPTION_EVENTS[event]} during {NATIVE_GAME_INTERRUPTION_STAGES[stage]}"


def check_native_game_display(row, report):
    display = report.get("display")
    if display is not None:
        if not isinstance(display, dict) or not display:
            raise ValueError("Invalid native Game display settings")
        settings = {"renderer": report["renderer"], **display}
        if row["compatibility"].setdefault("display", settings) != settings:
            raise ValueError("Game display settings differed between sessions")


def record_native_attempt(row, attempt, report):
    if not isinstance(report, dict):
        raise ValueError("Unreadable native Game result")
    raw = row.setdefault("raw", [])
    attempt["raw_index"] = len(raw)
    raw.append(report)
    if report.get("error"):
        raise RuntimeError(report["error"])
    interruption = report.get("interruption")
    if interruption is None:
        sample = game_sample(report)
        if report.get("boot_mode") != execution.NATIVE_LIBRARY_BOOT_MODE:
            raise ValueError("Native Game did not confirm a Library launch")
        check_native_game_display(row, report)
        if report.get("display") is None:
            raise ValueError("Missing native Game display settings")
        row.setdefault("samples", []).append(sample)
        attempt["outcome"] = "valid"
        return
    if not isinstance(interruption, dict) or set(interruption) != {"event", "stage"}:
        raise ValueError("Unreadable native Game interruption")
    event, stage = interruption["event"], interruption["stage"]
    if not isinstance(event, str) or not isinstance(stage, str):
        raise ValueError("Unreadable native Game interruption")
    reason = check_interrupted_game(report, event, stage)
    if stage != "initial_focus" and report.get("boot_mode") != execution.NATIVE_LIBRARY_BOOT_MODE:
        raise ValueError("Interrupted native Game did not confirm a Library launch")
    check_native_game_display(row, report)
    attempt.update(outcome="interrupted", event=event, stage=stage, reason=reason)


def game_cap_warning(case, samples):
    for index, sample in enumerate(samples, start=1):
        fps = sample["fps"]
        if fps >= GAME_CAP_WARNING_FPS:
            return (f"Warning: {case} sample {index} reached {fps:.3f} FPS and is approaching "
                    "the 4x PAL playback limit. Measuring higher throughput requires a decision "
                    "about raising the application's playback speed limit.")
    return None


def load_reference(path):
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return {}, "Reference file is missing"
    except (ValueError, OSError) as error:
        return {}, f"Reference file could not be read: {error}"
    if not isinstance(data, dict) or data.get("schema") != SCHEMA or not isinstance(data.get("cases"), dict):
        return {}, "Reference schema is incompatible"
    return data["cases"], None


def case_compatibility(case, compatibility, *, reference=False):
    if not isinstance(compatibility, dict):
        return compatibility
    if case in BROWSER_CASES:
        build = compatibility.get("build")
        if isinstance(build, dict) and "web_pipeline_sha256" in build:
            compatibility = {**compatibility, "build": {
                key: value for key, value in build.items() if key != "web_pipeline_sha256"
            }}
    if case not in GAME_CASES:
        return compatibility
    display = compatibility.get("display")
    if isinstance(display, dict) and "display_refresh_hz" in display:
        # Earlier Game results and references recorded the monitor refresh rate.
        compatibility = {**compatibility, "display": {
            key: value for key, value in display.items() if key != "display_refresh_hz"
        }}
    if reference:
        workload = compatibility.get("workload")
        if isinstance(workload, dict) and "rom_sha256" in workload:
            # Earlier Game references included this digest as calibration provenance.
            compatibility = {**compatibility, "workload": {
                key: value for key, value in workload.items() if key != "rom_sha256"
            }}
    return compatibility


def compare_case(case, row, reference, missing_reason=None, *, cap_warning=None):
    result = {**row, "median_fps": None, "reference_fps": None,
              "tolerance": None, "change_percent": None,
              "minimum_fps": None, "maximum_fps": None, "reason": None}
    samples = row.get("samples", [])
    if len(samples) == SERIES:
        result["median_fps"] = statistics.median(sample["fps"] for sample in samples)
    if cap_warning:
        return {**result, "verdict": "failed", "reason": cap_warning}
    if row.get("error"):
        return {**result, "verdict": "failed", "reason": row["error"]}
    if row.get("missing_input"):
        return {**result, "verdict": "unverified", "reason": row["missing_input"]}
    if result["median_fps"] is None:
        return {**result, "verdict": "failed", "reason": "No complete measurement"}
    if not isinstance(reference, dict):
        return {**result, "verdict": "unverified", "reason": missing_reason or "Reference case is missing"}
    fps, tolerance = reference.get("reference_fps"), reference.get("tolerance")
    if (not positive_number(fps) or type(tolerance) not in (int, float)
            or not 0 <= tolerance < 1):
        return {**result, "verdict": "unverified", "reason": "Reference FPS or tolerance is invalid"}
    result.update(reference_fps=fps, tolerance=tolerance)
    if row["compatibility"].get("build", {}).get("local_overrides"):
        return {**result, "verdict": "unverified", "reason": LOCAL_OVERRIDES_REASON}
    if (case_compatibility(case, reference.get("compatibility"), reference=True)
            != case_compatibility(case, row["compatibility"])):
        return {**result, "verdict": "unverified", "reason": "Reference settings are incompatible"}
    median = result["median_fps"]
    minimum, maximum = fps * (1 - tolerance), fps * (1 + tolerance)
    change = 100 * ((median - fps) / fps)
    result.update(change_percent=change, minimum_fps=minimum, maximum_fps=maximum)
    if minimum <= median <= maximum:
        return {**result, "verdict": "passed"}
    direction = "below" if median < minimum else "above"
    return {**result, "verdict": "failed",
            "reason": f"{abs(change):.3f}% {direction} reference (limit {100 * tolerance:g}%)"}


def compare_results(report, path, *, scope="all", selected=None):
    if (not isinstance(report, dict) or report.get("schema") != SCHEMA
            or not isinstance(report.get("cases"), dict)):
        raise ValueError("Result schema is incompatible")
    cases = {key: report["cases"].get(key, {}) for key in (selected or FPS_SCOPES[scope])}
    warnings = {key: game_cap_warning(key, row.get("samples", []))
                for key, row in cases.items() if key in GAME_CASES}
    references, reason = load_reference(path)
    rows = {key: compare_case(key, cases[key], None if warnings.get(key) else references.get(key),
                              reason, cap_warning=warnings.get(key)) for key in cases}
    return rows, all(row["verdict"] == "passed" for row in rows.values())


def measure(row, case, directory, settings, native, *, artifacts=None):
    if case not in CASES:
        raise ValueError(f"Unknown Mixed Load FPS case {case!r}.")
    in_browser = case in BROWSER_CASES
    game = case in GAME_CASES
    media = {"rom": False, "disk": False}
    if game:
        try:
            media = game_media_identity()
        except FileNotFoundError as error:
            row["missing_input"] = str(error)
            return
        record_sample = partial(record_game_sample, row)
    compatibility = {
        "workload": {"sha256": sha256(PROGRAM), "entry": "0x001000", "standard": "PAL",
                     "memory_mib": 1, "model": "A500", **media},
        "build": build_settings(in_browser),
        "sampling": {"series": SERIES, "warmup": WARMUP, **(
            {"seconds": SECONDS, "speed": GAME_SPEED, "metric": "completed-emulated-fields"}
            if game else {"fields": FIELDS}
        )},
    }
    row["compatibility"] = compatibility
    if game and not in_browser:
        compatibility["workload"]["boot_mode"] = execution.NATIVE_LIBRARY_BOOT_MODE
    if in_browser:
        from playwright.sync_api import sync_playwright

        serve_distribution = execution.distribution_server()
        target = execution.WEB_GAME if game else execution.WEB_MIXED_LOAD_FPS
        if artifacts is None:
            dist = directory / case
            row["artifact_sha256"] = execution.web_build(
                dist, target, root=REPO_ROOT, execute=command, timeout=BUILD_TIMEOUT,
            )
        else:
            dist, row["artifact_sha256"] = artifacts.web(target)
        if game:
            compatibility["build"]["features"] = [GAME_FEATURE]
        with serve_distribution(dist) as url, sync_playwright() as playwright:
            if game:
                browser_window.measure(compatibility, url, playwright, settings, ADF, SERIES, record_sample)
            else:
                row["raw"] = browser_windowless.measure(compatibility, url, playwright, settings.browser_executable)
    elif game:
        native_window.measure(row, directory, settings, ADF, SERIES,
                              partial(record_native_attempt, row), artifacts=artifacts)
    else:
        row["raw"], row["artifact_sha256"] = native_windowless.measure(REPO_ROOT, execute=command)
    if game:
        if game_media_identity() != media:
            raise ValueError("The Mixed Load FPS ADF changed during the measurements")
    else:
        row["samples"] = uncapped_samples(row["raw"])
        if in_browser:
            if not native.get("samples"):
                raise ValueError("Native measurement is required to verify matching emulated work")
            verify_matching_work(native["raw"], row["raw"])


def print_report(rows):
    def metric(value, *, signed=False):
        if value is None:
            return "—"
        return f"{value:+.3f}%" if signed else f"{value:.3f}"

    print(f"[INFO] {'Case':<9} {'Median FPS':>11} {'Ref. FPS':>11} {'Change':>10}  Verdict")
    for key, row in rows.items():
        print(f"[INFO] {key:<9} {metric(row.get('median_fps')):>11} {metric(row.get('reference_fps')):>11} "
              f"{metric(row.get('change_percent'), signed=True):>10}  {row['verdict']}")
        if row.get("samples"):
            print("  " + ", ".join(f"{sample['fps']:.3f} FPS ({sample['count']} fields "
                                    f"in {sample['seconds']:.6f}s)"
                                   for sample in row["samples"]))
        if reason := row.get("reason"):
            label = "[WARN]" if reason.startswith("Warning:") else "[INFO]"
            print(f"{label} {reason}")


def measure_cases(selected, directory, source, artifacts=None, *, settings=None):
    # The browser engine compares its guest work against the native engine.
    selected = tuple(sorted(selected, key=tuple(CASES).index))
    directory.mkdir(parents=True, exist_ok=True)
    missing_rom = None
    if settings is None:
        settings = load_settings("engine")
        if any(case in GAME_CASES for case in selected):
            try:
                settings = load_settings("game")
            except (OSError, ValueError) as error:
                missing_rom = str(error)
    cases, supporting = {}, {}
    for case in selected:
        row = {"name": CASES[case]}
        cases[case] = row
        if case in GAME_CASES and missing_rom:
            row["missing_input"] = missing_rom
            continue
        if case == BROWSER_ENGINE_CASE and NATIVE_ENGINE_CASE not in cases:
            native = {"name": CASES[NATIVE_ENGINE_CASE], "purpose": "Verify matching emulated work"}
            supporting[NATIVE_ENGINE_CASE] = native
            print(f"[INFO] Measuring {NATIVE_ENGINE_CASE} as supporting evidence for {BROWSER_ENGINE_CASE}",
                  flush=True)
            try:
                measure(native, NATIVE_ENGINE_CASE, directory, settings, {}, artifacts=artifacts)
            except Exception as error:
                native["error"] = f"{type(error).__name__}: {error}"
        print(f"[INFO] Measuring {case} {row['name']}", flush=True)
        try:
            native = cases.get(NATIVE_ENGINE_CASE, supporting.get(NATIVE_ENGINE_CASE, {}))
            if artifacts is None:
                measure(row, case, directory, settings, native)
            else:
                measure(row, case, directory, settings, native, artifacts=artifacts)
        except Exception as error:
            row["error"] = f"{type(error).__name__}: {error}"
    if source_identity() != source:
        for row in cases.values():
            row.setdefault("error", "The source checkout changed during the measurements")
    result = {"schema": SCHEMA, "cases": cases}
    rows, _ = compare_results(result, REFERENCE, selected=selected)
    private_paths = private_path_pattern(settings, directory / KICKSTART_PATH.name)
    redact_diagnostics(rows, private_paths)
    redact_diagnostics(supporting, private_paths)
    return rows, supporting


def run_measurement(output_path, settings, *, scope="all"):
    resolved_output = output_path.resolve()
    if resolved_output == REFERENCE.resolve():
        raise ValueError("The report path must differ from the approved reference file.")
    if resolved_output in (PROGRAM.resolve(), ADF.resolve(), settings.kickstart_rom):
        raise ValueError("The report path must differ from the workload and boot media paths.")
    TEMP_ROOT.mkdir(parents=True, exist_ok=True)
    source = source_identity()
    cases = {case: {"name": CASES[case]} for case in FPS_SCOPES[scope]}
    with tempfile.TemporaryDirectory(dir=TEMP_ROOT, prefix="run-") as staging:
        directory = Path(staging)
        rows, _ = measure_cases(cases, directory, source, settings=settings)
    passed = all(row["verdict"] == "passed" for row in rows.values())
    result = {"schema": SCHEMA, "scope": scope, "source": source, "cases": rows, "passed": passed}
    publish_report(result, output_path)
    print_report(result["cases"])
    print(f"[INFO] Mixed Load FPS report: {output_path}", flush=True)
    return 0 if passed else 1


def run(results_dir=None, *, scope="all"):
    private_paths = None
    try:
        settings = load_settings(scope)
        private_paths = private_path_pattern(settings)
        report_dir = TEMP_ROOT if results_dir is None else Path(results_dir) / "mixed-load-fps"
        output_path = report_dir / ("result.json" if scope == "all" else f"{scope}.json")
        return run_measurement(output_path, settings, scope=scope)
    except (OSError, RuntimeError, ValueError) as error:
        print(f"[ERROR] {redact_paths(str(error), private_paths)}", flush=True)
        return 1
    except KeyboardInterrupt:
        print("[ERROR] Mixed Load FPS interrupted.", flush=True)
        return 130

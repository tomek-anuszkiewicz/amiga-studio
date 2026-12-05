"""Select FPS benchmark cases and combine results across suites and platforms."""

from dataclasses import dataclass
from pathlib import Path
import tempfile
import time


@dataclass(frozen=True)
class Case:
    suite: str
    id: str
    platform: str
    group: str
    workload: str


MIXED_LOAD_FPS = "mixed_load_fps"
FLOPPY_FPS = "floppy_fps"
MIXED_LOAD_FPS_CASES = (
    Case(MIXED_LOAD_FPS, "MX-FPS-01", "native", "engine", "Native machine loop, uncapped"),
    Case(MIXED_LOAD_FPS, "MX-FPS-02", "native", "game", "Native Game, emulated fields at 4x"),
    Case(MIXED_LOAD_FPS, "MX-FPS-03", "browser", "engine", "Browser worker machine loop, uncapped"),
    Case(MIXED_LOAD_FPS, "MX-FPS-04", "browser", "game", "Browser Game, emulated fields at 4x"),
)
FLOPPY_FPS_CASES = (
    Case(FLOPPY_FPS, "FL-FPS-01", "native", "engine", "read"),
    Case(FLOPPY_FPS, "FL-FPS-02", "native", "game", "read"),
    Case(FLOPPY_FPS, "FL-FPS-03", "browser", "engine", "read"),
    Case(FLOPPY_FPS, "FL-FPS-04", "browser", "game", "read"),
    Case(FLOPPY_FPS, "FL-FPS-05", "native", "engine", "write"),
    Case(FLOPPY_FPS, "FL-FPS-06", "native", "game", "write"),
    Case(FLOPPY_FPS, "FL-FPS-07", "browser", "engine", "write"),
    Case(FLOPPY_FPS, "FL-FPS-08", "browser", "game", "write"),
    Case(FLOPPY_FPS, "FL-FPS-09", "native", "engine", "inserted_stopped"),
    Case(FLOPPY_FPS, "FL-FPS-10", "browser", "engine", "inserted_stopped"),
    Case(FLOPPY_FPS, "FL-FPS-11", "native", "engine", "inserted_spinning"),
    Case(FLOPPY_FPS, "FL-FPS-12", "browser", "engine", "inserted_spinning"),
    Case(FLOPPY_FPS, "FL-FPS-13", "native", "engine", "ejected_spinning"),
    Case(FLOPPY_FPS, "FL-FPS-14", "browser", "engine", "ejected_spinning"),
)
CASES = MIXED_LOAD_FPS_CASES + FLOPPY_FPS_CASES
SUITES = (MIXED_LOAD_FPS, FLOPPY_FPS, "all")
GROUPS = ("engine", "game")
PLATFORMS = ("native", "browser", "all")


def resolve_selection(target, group, platform):
    if target in SUITES:
        suite = target
        selector = None if group == "all" else group
    else:
        case = next((case for case in CASES if case.id == target), None)
        if case is None:
            raise ValueError(f"Unknown FPS suite or case ID {target!r}. Choose a case ID or one of: {', '.join(SUITES)}.")
        if group not in ("all", case.group):
            raise ValueError(f"FPS case {case.id} belongs to the {case.group} group, so it cannot run with {group}.")
        suite, selector = case.suite, case.id
    if platform is None:
        platform = "native" if target == FLOPPY_FPS else "all"
    # Keep the platform value used in existing worker arguments and reports.
    return suite, selector, "both" if platform == "all" else platform


def select_cases(suite, selector=None, platform=None):
    if suite not in SUITES:
        raise ValueError(f"Unknown FPS suite {suite!r}. Choose {', '.join(SUITES)}.")
    if platform is None:
        platform = "native" if suite == FLOPPY_FPS and selector in (None, *GROUPS) else "all"
    elif platform == "both":
        platform = "all"
    if platform not in PLATFORMS:
        raise ValueError(f"Unknown FPS platform {platform!r}. Choose {', '.join(PLATFORMS)}.")
    in_suite = [case for case in CASES if suite in ("all", case.suite)]
    if selector is not None and selector not in GROUPS and not any(
        case.id == selector for case in in_suite
    ):
        raise ValueError(f"Unknown FPS case or group {selector!r} in suite {suite!r}.")
    selected = tuple(case for case in in_suite
                     if (selector is None or selector in (case.id, case.group))
                     and platform in ("all", case.platform))
    if not selected:
        raise ValueError(f"The FPS selection {suite} {selector or ''} has no {platform} cases.")
    return selected


def result_for_case(rows, case):
    return rows.get(case, {"verdict": "failed", "reason": "No result for the selected case."})


def run(results_dir, suite, selector, platform):
    from .execution import Artifacts, TEMP_ROOT, publish_report, source_identity
    from .floppy_fps import suite as floppy_fps
    from .mixed_load_fps import suite as mixed_load_fps

    try:
        cases = select_cases(suite, selector, platform)
        started = time.monotonic()
        source = source_identity()
        TEMP_ROOT.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=TEMP_ROOT, prefix="run-") as staging:
            directory = Path(staging)
            artifacts = Artifacts(directory)
            measured_rows = {}
            mixed_cases = [case for case in cases if case.suite == MIXED_LOAD_FPS]
            if mixed_cases:
                mixed_rows, supporting = mixed_load_fps.measure_cases(
                    [case.id for case in mixed_cases], directory / "mixed-load-fps", source, artifacts,
                )
                measured_rows.update({case.id: result_for_case(mixed_rows, case.id) for case in mixed_cases})
            else:
                supporting = {}
            for target in ("native", "browser"):
                floppy_cases = [case.id for case in cases if case.suite == FLOPPY_FPS and case.platform == target]
                if floppy_cases:
                    measured = floppy_fps.measure_cases(
                        floppy_cases, directory / target, source, platform=target, artifacts=artifacts,
                    )
                    measured_rows.update({case: result_for_case(measured, case) for case in floppy_cases})
        if source_identity() != source:
            for row in measured_rows.values():
                row.update(verdict="failed", reason="The source checkout changed during the measurements.")
        passed = all(row.get("verdict") == "passed" for row in measured_rows.values())
        rows = {case.id: {case.platform: measured_rows[case.id]} for case in cases}
        report = {"schema": 1, "suite": suite, "selector": selector, "platform": platform,
                  "source": source, "elapsed_seconds": time.monotonic() - started,
                  "cases": rows, "supporting_evidence": supporting, "passed": passed}
        name = "-".join(part for part in (suite, selector, platform) if part)
        output = (TEMP_ROOT if results_dir is None else Path(results_dir) / "fps") / f"{name}.json"
        publish_report(report, output)
        if mixed_cases:
            mixed_load_fps.print_report({case.id: measured_rows[case.id] for case in mixed_cases})
        for case in cases:
            if case.suite == FLOPPY_FPS:
                row = {"workload": case.workload, **measured_rows[case.id]}
                floppy_fps.print_report({case.id: row}, platform=case.platform if case.platform == "browser" else None)
        print(f"[INFO] FPS report: {output}", flush=True)
        return 0 if passed else 1
    except (OSError, RuntimeError, ValueError) as error:
        print(f"[ERROR] {error}", flush=True)
        return 1
    except KeyboardInterrupt:
        print("[ERROR] FPS interrupted.", flush=True)
        return 130

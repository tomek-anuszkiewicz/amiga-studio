"""Run focused FPS measurements and compare saved peak evidence."""

import json
from pathlib import Path
import subprocess
import tempfile
import time

from performance_evidence import publish_report

from . import execution, peak, selection

REPORT = "fps.json"


def inventory(cases):
    for case in cases:
        print(f"{case.id} ({case.platform}, {case.group}) {case.description}")
    return 0


def result_directory(parent):
    parent = execution.TEMP_ROOT if parent is None else Path(parent) / "fps"
    parent.mkdir(parents=True, exist_ok=True)
    return Path(tempfile.mkdtemp(dir=parent, prefix="run-"))


def selection_record(case):
    return {"id": case.id, "suite": case.suite, "platform": case.platform, "group": case.group}


def read_run(run_directory):
    path = Path(run_directory) / REPORT
    report = json.loads(path.read_bytes())
    if (type(report.get("schema")) is not int or report["schema"] != 1
            or report.get("mode") not in {"measure", "check", "compare"}):
        raise ValueError("The saved FPS run has an incompatible report format.")
    by_id = {case.id: case for case in selection.CASES}
    rows = report["cases"]
    if not isinstance(rows, list) or not rows:
        raise ValueError("The saved FPS run contains no case records.")
    cases = tuple(by_id[row["case_id"]] for row in rows)
    if len(set(cases)) != len(cases) or report["selection"] != [selection_record(case) for case in cases]:
        raise ValueError("The saved FPS run does not match its case selection.")
    return cases, rows


def print_result(row):
    observed = row.get("peak")
    reference = row.get("reference")
    metric = f"{observed['fps']:.3f} FPS" if observed else "no valid peak"
    expected = f", approved {reference['fps']:.3f} FPS" if reference else ""
    print(f"[INFO] {row['case_id']} {row['verdict']}, {metric}{expected}", flush=True)
    if reason := row.get("reason"):
        print(f"[INFO] {reason}", flush=True)


def run(cases, results_dir=None, *, check=False):
    return execute(tuple(cases), results_dir, mode="check" if check else "measure")


def compare(run_directory):
    try:
        cases, rows = read_run(run_directory)
    except (OSError, ValueError, AttributeError, KeyError, TypeError) as error:
        print(f"[ERROR] Could not read the saved FPS run. {error}", flush=True)
        return 1
    return execute(cases, None, mode="compare", previous=rows)


def execute(cases, results_dir, *, mode, previous=None):
    try:
        directory = result_directory(results_dir)
    except OSError as error:
        print(f"[ERROR] Could not create the FPS run directory. {error}", flush=True)
        return 1
    expected = "measured" if mode == "measure" else "passed"
    report = {"schema": 1, "mode": mode, "selection": [selection_record(case) for case in cases],
              "cases": [], "status": "failed", "started_ns": time.monotonic_ns()}
    try:
        prepared = peak.prepare(directory, cases, calibration=mode == "measure")
        report["source"] = prepared.source
        for index, case in enumerate(cases):
            row = (prepared.run_case(case) if previous is None
                   else prepared.compare_case(case, previous[index]))
            report["cases"].append(row)
            print_result(row)
            if row["verdict"] == "interrupted":
                raise KeyboardInterrupt
        if all(row["verdict"] == expected for row in report["cases"]):
            report["status"] = expected
    except KeyboardInterrupt:
        report.update(status="interrupted", reason="FPS verification was interrupted.")
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        report["reason"] = str(error)
    report["finished_ns"] = time.monotonic_ns()
    count = len(report["cases"])
    report["pending"] = [case.id for case in cases[count:]]
    path = directory / REPORT
    try:
        publish_report(report, path)
    except (OSError, ValueError) as error:
        print(f"[ERROR] Could not publish the FPS report. {error}", flush=True)
        return 130 if report["status"] == "interrupted" else 1
    print(f"[INFO] FPS report: {path}", flush=True)
    if reason := report.get("reason"):
        print(f"[{report['status'].upper()}] {reason}", flush=True)
    return 0 if report["status"] == expected else 130 if report["status"] == "interrupted" else 1

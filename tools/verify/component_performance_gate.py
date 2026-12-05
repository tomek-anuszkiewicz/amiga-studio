"""Measure an explicit quick selection against a read-only performance reference."""

import argparse
import json
import sys
import tempfile
import time
from pathlib import Path

from component_performance import CASES, measure_selection
from component_performance_compare import (
    INITIAL_ADAPTIVE_SAMPLES,
    MAXIMUM_ADAPTIVE_SAMPLES,
    SCHEMA_VERSION,
    compare,
    document_cases,
    positive_integer,
    read_json,
    report_decimal,
)
from repository import REPO_ROOT


def write_report(path, report):
    with path.open("x", encoding="utf-8") as output:
        json.dump(report, output, indent=2, allow_nan=False, default=report_decimal)
        output.write("\n")


def measurement_settings(reference, verdict, case_ids):
    expected_cases = set(case_ids)
    reference_cases = reference["cases"]
    missing = expected_cases - reference_cases.keys()
    extra = reference_cases.keys() - expected_cases
    settings = {}
    for case_id in case_ids:
        case = verdict["cases"][case_id]
        if case["reason"] != "missing_attempt":
            continue
        protocol = reference_cases[case_id]["protocol"]
        if not positive_integer(protocol.get("minimum_ms")):
            case["reason"] = "invalid_reference"
        else:
            settings[case_id] = (protocol["minimum_ms"], protocol["sample_count"])
    if missing or extra:
        verdict.update(reason="reference_selection_mismatch", missing_reference_cases=sorted(missing),
                       unexpected_reference_cases=sorted(extra))
        return {}
    if len(settings) != len(case_ids):
        return {}
    return settings


def acquire(settings, directory):
    start = time.perf_counter()
    error = None
    measured = {}
    try:
        measured = measure_selection(settings, directory)
        rows = document_cases(measured, "measurement")
        if rows.keys() != settings.keys() or any(type(row) is not list or len(row) != 1 for row in rows.values()):
            raise ValueError("The measurement must report one attempt for each selected case.")
    except (OSError, ValueError) as problem:
        error = str(problem)

    directory.mkdir(exist_ok=True)
    report = measured if error is None else {"measurement": measured, "error": error}
    write_report(directory / "attempts.json", report)
    acquired = {}
    for case_id in settings:
        row = rows[case_id][0] if error is None else {"status": "unverified", "reason": error}
        if isinstance(row, dict):
            row = {**row, "attempt_directory": directory.name}
        acquired[case_id] = row
    return {
        "case_ids": list(settings),
        "attempt_report": f"{directory.name}/attempts.json",
        "elapsed_seconds": time.perf_counter() - start,
        "builds": measured.get("builds", {}) if isinstance(measured, dict) else {},
    }, acquired


def can_retry(case, adaptive):
    reasons = ("needs_confirmation",) if adaptive else ("needs_confirmation", "no_clean_attempt")
    return (case["reason"] in reasons
            and all(row["status"] in ("clean", "disturbed") for row in case["attempts"]))


def needs_sample(case):
    return (case["reason"] in ("no_clean_attempt", "needs_confirmation")
            and case["attempts"][-1]["status"] == "disturbed")


def acquire_additional_samples(reference, settings, adaptive, attempt_path, attempts, rounds, verdict):
    for count in range(INITIAL_ADAPTIVE_SAMPLES + 1, MAXIMUM_ADAPTIVE_SAMPLES + 1):
        supplemental = {case_id: (duration, 1)
                        for case_id, (duration, _) in settings.items()
                        if case_id in adaptive and needs_sample(verdict["cases"][case_id])}
        if not supplemental:
            break
        sample_path = attempt_path.with_name(f"{attempt_path.name}-series-{count:02d}")
        record, acquired = acquire(supplemental, sample_path)
        rounds.append(record)
        for case_id, row in acquired.items():
            attempts["cases"][case_id][-1]["measurements"].append(row)
        verdict = compare(reference, attempts)
    return verdict


def run_gate(reference_path, case_ids, directory):
    start = time.perf_counter()
    rounds = []
    attempts = {"schema_version": SCHEMA_VERSION, "cases": {case_id: [] for case_id in case_ids}}
    try:
        reference = read_json(reference_path)
        verdict = compare(reference, attempts)
    except (OSError, ValueError) as error:
        verdict = {
            "schema_version": SCHEMA_VERSION,
            "status": "unverified",
            "reason": "invalid_reference",
            "detail": str(error),
            "cases": {case_id: {"status": "unverified", "reason": "invalid_reference", "attempts": []}
                      for case_id in case_ids},
        }
    else:
        settings = measurement_settings(reference, verdict, case_ids)
        adaptive = {case_id for case_id in settings
                    if "maximum_sample_count" in reference["cases"][case_id]["protocol"]}
        for number in range(1, verdict["max_attempts"] + 1):
            if not settings:
                break
            attempt_path = directory / f"attempt-{number:02d}"
            record, acquired = acquire(settings, attempt_path)
            rounds.append(record)
            for case_id, row in acquired.items():
                attempts["cases"][case_id].append({"measurements": [row]} if case_id in adaptive else row)
            verdict = compare(reference, attempts)
            verdict = acquire_additional_samples(reference, settings, adaptive, attempt_path, attempts, rounds, verdict)
            settings = {case_id: case_settings for case_id, case_settings in settings.items()
                        if can_retry(verdict["cases"][case_id], case_id in adaptive)}
    verdict.update(required_cases=list(case_ids), rounds=rounds, elapsed_seconds=time.perf_counter() - start)
    write_report(directory / "gate.json", verdict)
    return verdict


def results_directory(path, *, parent):
    if path is not None:
        path = path.resolve()
        path.mkdir(parents=True, exist_ok=False)
        return path
    parent = parent.resolve() if parent is not None else REPO_ROOT / ".agent/tmp/component-performance"
    parent.mkdir(parents=True, exist_ok=True)
    return Path(tempfile.mkdtemp(prefix="gate-", dir=parent))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", required=True, type=Path, help="reference for exactly the selected cases")
    parser.add_argument("--case", action="append", choices=CASES, required=True, help="select a required case")
    output = parser.add_mutually_exclusive_group()
    output.add_argument("--results-dir", type=Path, help="new directory for the attempts and the verdict")
    output.add_argument("--results-parent", type=Path, help="parent directory for a fresh gate run directory")
    args = parser.parse_args(argv)
    if len(args.case) != len(set(args.case)):
        parser.error("select each required case only once")
    try:
        directory = results_directory(args.results_dir, parent=args.results_parent)
        verdict = run_gate(args.reference, args.case, directory)
    except OSError as error:
        print(f"Component performance gate could not save its report ({error}).", file=sys.stderr)
        return 2
    for case_id in args.case:
        case = verdict["cases"][case_id]
        print(f"{case_id} {case['status']} ({case['reason']})")
    print(f"Component performance gate {verdict['status']} ({verdict['reason']}) in "
          f"{verdict['elapsed_seconds']:.2f} seconds. Results in {directory}")
    return int(verdict["status"] != "passed")


if __name__ == "__main__":
    sys.exit(main())

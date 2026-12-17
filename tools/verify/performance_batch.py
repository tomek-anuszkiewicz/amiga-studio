"""Prepare and run the complete performance selection in one serial batch."""

from dataclasses import dataclass
from fractions import Fraction
from hashlib import sha256
import json
from math import isfinite
from pathlib import Path
import subprocess
import tempfile
import time

from commit_handoff import (
    DOCUMENTS_OUTSIDE_BUILD, differences, formatting_only, locator, ordinary_outputs, read_document, snapshot,
)
from performance_evidence import publish_report, valid_digest
from tools.repository import git


REPORT = "performance.json"
RESULTS_FOLDER = "performance"
COMPARISON_INPUTS = {
    "benchmarks/floppy_fps_reference.json",
    "benchmarks/mixed_load_fps_reference.json",
    "tests/fps/reference.py",
    "benchmarks/component_performance_reference.json",
    "tools/verify/component_performance_peak_compare.py",
}
CASE_ERRORS = (OSError, RuntimeError, ValueError, subprocess.SubprocessError)
ACCEPTANCE_STATUSES = {"passed", "failed", "unverified", "incorrect"}
ORIGINS = {"measured", "reused"}


@dataclass(frozen=True)
class SelectedCase:
    id: str
    backend: str
    platform: str
    group: str
    argument: object

    def selection(self):
        return {"id": self.id, "backend": self.backend, "platform": self.platform, "group": self.group}


def select_batch(words=(), *, backend=None):
    from component_performance import CASES as COMPONENT_CASES, COMPONENTS
    from fps.selection import CASES as FPS_CASES

    component_groups = {target: name for name, (target, _) in COMPONENTS.items()}
    cases = tuple(SelectedCase(case.id, "fps", case.platform, case.group, case) for case in FPS_CASES)
    cases += tuple(SelectedCase(case, "component", "native", component_groups[target], case)
                   for case, target in COMPONENT_CASES.items())
    if backend is not None:
        cases = tuple(case for case in cases if case.backend == backend)
    if not cases or len({case.id for case in cases}) != len(cases):
        raise ValueError("The performance inventories require distinct case IDs")
    if not words:
        return cases
    if len(words) == 2 and words[0] in ("case", "group"):
        field, value = words
        if field == "group" and backend != "component":
            raise ValueError("Group selection requires bench components")
        chosen = tuple(case for case in cases if (case.id if field == "case" else case.group) == value)
        if chosen:
            return chosen
        raise ValueError(f"Unknown benchmark {field}: {value}")
    raise ValueError("Select an exact case with case ID or a component group with group NAME")


def preview(cases, *, calibration=False, pending=False):
    profile = "Calibration" if calibration else "Performance"
    print(f"  {profile}: Prepare every selected benchmark before the first case")
    for case in cases:
        print(f"  {profile}: {case.id} ({case.platform}, {case.group})")
    if pending:
        print("[PLAN] Performance remains pending after the ordinary-only phase.")


def prepare_backends(directory, cases, calibration, report):
    runners = {}
    for backend in ("fps", "component"):
        arguments = tuple(case.argument for case in cases if case.backend == backend)
        if not arguments:
            continue
        row = {"backend": backend, "started_ns": time.monotonic_ns(), "status": "failed"}
        report["preparation"].append(row)
        try:
            if backend == "fps":
                from fps.peak import prepare
            else:
                from component_performance_peak import prepare
            runners[backend] = prepare(directory / backend, arguments, calibration=calibration,
                                       run_directory=directory)
            row["status"] = "passed"
        except KeyboardInterrupt:
            row["status"] = "interrupted"
            raise
        except (*CASE_ERRORS, AttributeError, KeyError, TypeError) as error:
            row["reason"] = str(error)
        finally:
            row["finished_ns"] = time.monotonic_ns()
    return runners


def read_acceptance(path, selection):
    previous, checksum = read_document(path)
    if (previous.get("schema") != 1 or previous.get("mode") != "acceptance"
            or previous.get("status") not in {"passed", "failed"} or previous.get("selection") != selection):
        raise ValueError("An acceptance report that finished this exact performance selection is required")
    rows = previous.get("cases")
    if (not isinstance(rows, list) or len(rows) != len(selection)
            or previous.get("pending") != [] or "source_after" in previous):
        raise ValueError("The earlier performance report lacks a complete case inventory")
    for expected, row in zip(selection, rows):
        if (not isinstance(row, dict) or any(row.get(key) != value for key, value in expected.items())
                or row.get("status") not in ACCEPTANCE_STATUSES):
            raise ValueError("The earlier performance report lacks a completed case record for " + expected["id"])
        result = row.get("result")
        origin = row.get("origin")
        if result is None and row["status"] in {"failed", "unverified"} and isinstance(row.get("reason"), str):
            continue
        if (not isinstance(result, dict) or result.get("case_id") != expected["id"]
                or result.get("verdict") != row["status"] or origin not in ORIGINS
                or (origin == "reused" and not isinstance(previous.get("reuse"), dict))):
            raise ValueError("The earlier performance report lacks a completed result for " + expected["id"])
    all_passed = all(row["status"] == "passed" for row in rows)
    if (previous["status"] == "passed") != all_passed:
        raise ValueError("The earlier performance verdict differs from its case records")
    return previous, checksum


def read_reuse(root, path, selection, candidate):
    previous, checksum = read_acceptance(path, selection)
    prior = previous["source"]
    changes = differences(prior, candidate)
    return previous["cases"], {"report": {"path": locator(root, path), "sha256": checksum},
                               "source_revision": prior["revision"], "changes": changes}


def acquisition_changed(case, changes):
    for path, difference in changes.items():
        if path in COMPARISON_INPUTS or path in DOCUMENTS_OUTSIDE_BUILD or formatting_only(path, difference):
            continue
        if path.startswith("tests/fps/") and case.backend == "component":
            continue
        if path.startswith("tools/verify/component_performance") and case.backend == "fps":
            continue
        return True
    return False


def recorded_observations(case, prior):
    if prior is None or prior["status"] == "incorrect" or not (result := prior.get("result")):
        return None
    # A prior pass must still prove its evidence. For an unsuccessful verdict,
    # these fields show that workload and timing checks preceded comparison.
    if (prior["status"] == "passed"
            or case.backend == "fps" and result.get("peak") is not None
            or case.backend == "component" and result.get("functional_checks") == "passed"):
        return result
    return None


def compare_retained(case, runner, earlier):
    try:
        result = runner.compare_case(case.argument, earlier)
    except FileNotFoundError as error:
        if case.backend != "component":
            raise
        filename = Path(error.filename).name if error.filename else "observation"
        return None, f"The retained component file {filename} is missing."
    if case.backend == "fps" and isinstance(result, dict) and result.get("observations_unavailable") is True:
        return None, result["reason"]
    return result, None


def run_case(row, case, runner, prior, changes, calibration):
    row["started_ns"] = time.monotonic_ns()
    print(f"[RUN] {case.id}", flush=True)
    try:
        inputs = runner.evidence_inputs(case.argument)
        earlier = recorded_observations(case, prior)
        reusable = (earlier is not None and inputs is not None and earlier.get("inputs") == inputs
                    and not acquisition_changed(case, changes))
        row["origin"] = "reused" if reusable else "measured"
        reuse_failure = None
        if reusable:
            result, reuse_failure = compare_retained(case, runner, earlier)
        if not reusable or reuse_failure is not None:
            if reuse_failure is not None:
                row.update(origin="measured", reuse_failure={"reason": reuse_failure})
            result = runner.run_case(case.argument)
        if (not isinstance(result, dict) or result.get("case_id") != case.id
                or result.get("inputs") != inputs
                or result.get("verdict") not in ACCEPTANCE_STATUSES | {"measured", "interrupted"}):
            raise ValueError("The case produced a missing or invalid evidence record")
        status = result["verdict"]
        if status == ("passed" if calibration else "measured"):
            raise ValueError(f"The case reported {status} in the wrong verification mode")
        if status in {"passed", "measured"}:
            try:
                validate_build(case, inputs)
            except ValueError as error:
                status = "unverified"
                result.update(verdict=status, reason=str(error))
        row.update(status=status, result=result)
    except KeyboardInterrupt:
        row["status"] = "interrupted"
        raise
    except (*CASE_ERRORS, KeyError, TypeError) as error:
        row.update(status="failed", reason=str(error))
    finally:
        row["finished_ns"] = time.monotonic_ns()
        print(f"[{row['status'].upper()}] {case.id}", flush=True)


def validate_build(case, inputs):
    if not isinstance(inputs, dict):
        raise ValueError("The benchmark result lacks a build receipt.")
    if case.backend == "fps":
        from fps.reference import validate_build as validate_fps_build

        if case.id == "MX-FPS-03" and "native_support" not in inputs:
            raise ValueError("The benchmark result lacks a Native Engine support receipt.")
        validate_fps_build(inputs)
    else:
        from component_performance_peak_compare import validate_build as validate_component_build

        validate_component_build(inputs)


def native_slowdowns(cases, rows):
    """Report only valid native observations compared with compatible references."""
    slow = []
    for case, row in zip(cases, rows, strict=True):
        if case.platform != "native" or row["status"] != "failed":
            continue
        result = row.get("result") or {}
        reference = result.get("reference")
        if not isinstance(reference, dict) or not isinstance(result.get("peak"), dict):
            continue
        try:
            validate_build(case, result.get("inputs"))
        except (KeyError, TypeError, ValueError):
            continue
        if case.backend == "fps":
            minimum = (result.get("comparison") or {}).get("minimum_fps")
            measured = result["peak"].get("fps")
            is_slow = (reference.get("approved") is True
                       and valid_digest(reference.get("file_sha256"))
                       and positive_number(measured) and positive_number(minimum) and measured < minimum)
        else:
            is_slow = component_slow(case.id, result, reference)
        if is_slow:
            slow.append(case.id)
    return slow


def positive_number(value):
    return type(value) in (int, float) and isfinite(value) and value > 0


def component_slow(case_id, result, reference):
    from component_performance_peak_compare import acceptance_band

    peak = result["peak"]
    duration = peak.get("execution_ns")
    units = peak.get("verified_units")
    if (result.get("functional_checks") != "passed" or not valid_digest(reference.get("sha256"))
            or not reference.get("id") or type(duration) is not int or type(units) is not int
            or duration <= 0 or units <= 0):
        return False
    try:
        _, maximum = acceptance_band(case_id, reference)
    except ValueError:
        return False
    return Fraction(duration, units) > maximum


def staged_identity(root):
    return sha256(git(root, "ls-files", "--stage", "-z")).hexdigest()


def measure_batch(cases, rows, runners, preparation, prior, changes, calibration, report):
    preparation_errors = {row["backend"]: row.get("reason", "Preparation failed")
                          for row in preparation if row["status"] == "failed"}
    for case, row, earlier in zip(cases, rows, prior):
        if case.backend in preparation_errors:
            reason = preparation_errors[case.backend]
            row.update(status="unverified", reason=reason)
            print(f"[UNVERIFIED] {case.id} {reason}", flush=True)
        else:
            run_case(row, case, runners[case.backend], earlier, changes, calibration)
        if row["status"] == "interrupted":
            reason = row.get("reason") or row.get("result", {}).get("reason")
            report["reason"] = reason or "Performance verification was interrupted"
            raise KeyboardInterrupt


def outcome(report, expected):
    for row in report["cases"]:
        if row["status"] != expected:
            reason = row.get("reason") or row.get("result", {}).get("reason")
            report["reason"] = f"{row['id']} did not pass" + (f": {reason}" if reason else "")
            report["status"] = "failed"
            return
    report.pop("reason", None)
    report["status"] = expected


def run(root, parent, cases, *, calibration=False, ordinary=None, candidate=None, reuse=None, blocked=None):
    """Keep the original results and publish a new aggregate outcome for this attempt."""
    parent = parent or root / ".agent/tmp/verification"
    runs = parent / RESULTS_FOLDER
    runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(dir=runs, prefix="run-"))
    outputs = (*ordinary_outputs(parent), runs)
    selection = [case.selection() for case in cases]
    rows = [{**entry, "status": "pending"} for entry in selection]
    mode = "calibration" if calibration else "acceptance"
    report = {"schema": 1, "mode": mode,
              "status": "pending", "selection": selection, "cases": rows, "preparation": [],
              "ordinary": ordinary, "started_ns": time.monotonic_ns()}
    expected = "measured" if calibration else "passed"
    try:
        current = snapshot(root, outputs)
        report["source"] = current
        if candidate is not None and current != candidate:
            blocked = "The candidate changed after ordinary verification"
        if blocked:
            report["reason"] = blocked
        else:
            prior = [None] * len(cases)
            changes = {}
            if reuse is not None:
                prior, report["reuse"] = read_reuse(root, reuse, selection, current)
                changes = report["reuse"]["changes"]
            index = staged_identity(root) if ordinary is not None and not calibration else None
            if index is not None:
                report["candidate_index_sha256"] = index

            def validate_candidate(phase, *, invalidate=True):
                after = snapshot(root, outputs)
                if after != current or (index is not None and staged_identity(root) != index):
                    if invalidate:
                        report.update(status="invalid", source_after=after)
                    raise ValueError(f"The source checkout changed during {phase}")

            runners = prepare_backends(directory, cases, calibration, report)
            validate_candidate("benchmark preparation", invalidate=False)
            measure_batch(cases, rows, runners, report["preparation"], prior, changes, calibration, report)
            validate_candidate("performance verification")
            outcome(report, expected)

            if not calibration and report["status"] == "failed":
                slow = report["native_slowdowns"] = native_slowdowns(cases, rows)
                if slow:
                    print("[INFO] Valid native slowdowns: " + ", ".join(slow), flush=True)
    except KeyboardInterrupt:
        report["status"] = "interrupted"
        report.setdefault("reason", "Performance verification was interrupted")
    except (*CASE_ERRORS, AttributeError, KeyError, TypeError) as error:
        if report["status"] != "invalid":
            report["status"] = "failed"
        report["reason"] = str(error)
    report["pending"] = [row["id"] for row in report["cases"] if row["status"] == "pending"]
    report["finished_ns"] = time.monotonic_ns()
    path = directory / REPORT
    publish_report(report, path)
    print(f"[INFO] Performance report: {locator(root, path)}", flush=True)
    if "reason" in report:
        print(f"[{report['status'].upper()}] {report['reason']}", flush=True)
    if report["pending"]:
        print("[PENDING] " + ", ".join(report["pending"]), flush=True)
    code = 0 if report["status"] == expected else 130 if report["status"] == "interrupted" else 1
    return code, path, report

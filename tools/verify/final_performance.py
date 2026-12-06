"""Prepare and run the complete performance selection in one serial batch."""

from dataclasses import dataclass
from pathlib import Path
import subprocess
import tempfile
import time

from commit_handoff import differences, formatting_only, locator, ordinary_outputs, read_document, snapshot
from fps.execution import publish_report


REPORT = "performance.json"
RESULTS_FOLDER = "final-performance"
COMPARISON_INPUTS = {
    "benchmarks/fps_peak_reference.json",
    "tools/verify/fps/final_reference.py",
    "benchmarks/component_performance_final_reference.json",
    "tools/verify/component_performance_final_compare.py",
}
CASE_ERRORS = (OSError, RuntimeError, ValueError, subprocess.SubprocessError)


@dataclass(frozen=True)
class SelectedCase:
    id: str
    backend: str
    platform: str
    group: str
    argument: object

    def selection(self):
        return {"id": self.id, "backend": self.backend, "platform": self.platform, "group": self.group}


def select_batch(words=()):
    from component_performance import CASES as COMPONENT_CASES, COMPONENTS
    from fps.selection import CASES as FPS_CASES

    component_groups = {target: name for name, (target, _) in COMPONENTS.items()}
    cases = tuple(SelectedCase(case.id, "fps", case.platform, case.group, case) for case in FPS_CASES)
    cases += tuple(SelectedCase(case, "component", "native", component_groups[target], case)
                   for case, target in COMPONENT_CASES.items())
    if not cases or len({case.id for case in cases}) != len(cases):
        raise ValueError("The performance inventories require distinct case IDs")
    if not words:
        return cases
    if len(words) == 2 and words[0] == "case":
        chosen = tuple(case for case in cases if case.id == words[1])
        if chosen:
            return chosen
        raise ValueError(f"Unknown final performance case: {words[1]}")
    raise ValueError("Use runner bench final-performance [case ID]")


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
                from fps.final import prepare
            else:
                from component_performance_final import prepare
            runners[backend] = prepare(directory / backend, arguments, calibration=calibration,
                                       run_directory=directory)
            row["status"] = "passed"
        except KeyboardInterrupt:
            row["status"] = "interrupted"
            raise
        finally:
            row["finished_ns"] = time.monotonic_ns()
    return runners


def read_reuse(root, path, selection, candidate):
    previous, checksum = read_document(path)
    if (previous.get("schema") != 1 or previous.get("mode") != "acceptance"
            or previous.get("status") not in {"passed", "failed"} or previous.get("selection") != selection):
        raise ValueError("Reuse requires an acceptance report that finished this exact performance selection")
    rows = previous.get("cases")
    if not isinstance(rows, list) or len(rows) != len(selection) or previous.get("pending"):
        raise ValueError("The earlier performance report lacks a complete case inventory")
    for expected, row in zip(selection, rows):
        if (not isinstance(row, dict) or any(row.get(key) != value for key, value in expected.items())
                or not isinstance(row.get("result"), dict) or row["result"].get("case_id") != expected["id"]
                or row.get("status") not in {"passed", "failed"}
                or row["result"].get("verdict") != row["status"]):
            raise ValueError("The earlier performance report lacks a completed result for " + expected["id"])
    prior = previous["source"]
    changes = differences(prior, candidate)
    return rows, {"report": {"path": locator(root, path), "sha256": checksum},
                  "source_revision": prior["revision"], "changes": changes}


def acquisition_changed(case, changes):
    for path, difference in changes.items():
        if path in COMPARISON_INPUTS or formatting_only(path, difference):
            continue
        if (path.startswith("tools/verify/fps/") and path != "tools/verify/fps/execution.py"
                and case.backend == "component"):
            continue
        if path.startswith("tools/verify/component_performance") and case.backend == "fps":
            continue
        return True
    return False


def run_case(row, case, runner, prior, changes, calibration):
    row["started_ns"] = time.monotonic_ns()
    print(f"[RUN] {case.id}", flush=True)
    try:
        inputs = runner.evidence_inputs(case.argument)
        reusable = (prior is not None and not acquisition_changed(case, changes)
                    and prior["result"].get("inputs") == inputs)
        row["origin"] = "reused" if reusable else "measured"
        if reusable:
            result = runner.compare_case(case.argument, prior["result"])
        else:
            result = runner.run_case(case.argument)
        if (not isinstance(result, dict) or result.get("case_id") != case.id
                or result.get("inputs") != inputs
                or result.get("verdict") not in {"passed", "measured", "failed", "unverified",
                                                "incorrect", "interrupted"}):
            raise ValueError("The case produced a missing or invalid evidence record")
        status = result["verdict"]
        if status == ("passed" if calibration else "measured"):
            raise ValueError(f"The case reported {status} in the wrong verification mode")
        row.update(status=status, result=result)
    except KeyboardInterrupt:
        row["status"] = "interrupted"
        raise
    except (*CASE_ERRORS, KeyError, TypeError) as error:
        row.update(status="failed", reason=str(error))
    finally:
        row["finished_ns"] = time.monotonic_ns()
        print(f"[{row['status'].upper()}] {case.id}", flush=True)


def run(root, parent, cases, *, calibration=False, ordinary=None, candidate=None, reuse=None, blocked=None):
    """Keep the original results and publish a new aggregate outcome for this attempt."""
    parent = parent or root / ".agent/tmp/verification"
    runs = parent / RESULTS_FOLDER
    runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(dir=runs, prefix="run-"))
    outputs = (*ordinary_outputs(parent), runs)
    selection = [case.selection() for case in cases]
    rows = [{**entry, "status": "pending"} for entry in selection]
    report = {"schema": 1, "mode": "calibration" if calibration else "acceptance",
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
            runners = prepare_backends(directory, cases, calibration, report)
            if snapshot(root, outputs) != current:
                raise ValueError("The source checkout changed during benchmark preparation")
            final_status = expected
            for case, row, earlier in zip(cases, rows, prior):
                run_case(row, case, runners[case.backend], earlier, changes, calibration)
                if row["status"] != expected:
                    final_status = "failed"
                    if not calibration:
                        reason = row.get("reason") or row.get("result", {}).get("reason")
                        report["reason"] = f"{case.id} did not pass" + (f": {reason}" if reason else "")
                        final_status = "interrupted" if row["status"] == "interrupted" else "failed"
                        break
            after = snapshot(root, outputs)
            if after != current:
                report.update(status="invalid", source_after=after,
                              reason="The source checkout changed during performance verification")
            else:
                report["status"] = final_status
    except KeyboardInterrupt:
        report.update(status="interrupted", reason="Performance verification was interrupted")
    except (*CASE_ERRORS, AttributeError, KeyError, TypeError) as error:
        report.update(status="failed", reason=str(error))
    report["pending"] = [row["id"] for row in rows if row["status"] == "pending"]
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

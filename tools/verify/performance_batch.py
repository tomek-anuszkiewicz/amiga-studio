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
    DOCUMENTS_OUTSIDE_BUILD, differences, formatting_only, locator, ordinary_outputs, read_document, reference,
    snapshot,
)
from performance_evidence import publish_report
from tools.native_pgo import ProvisionalProfile, SHA256
from tools.repository import git


REPORT = "performance.json"
RESULTS_FOLDER = "performance"
REFRESH_DIRECTORY = Path(".agent/tmp/verification/native-pgo-refresh")
MIXED_BROWSER = "MX-FPS-03"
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


def prepare_backends(directory, cases, calibration, report, *, provisional_profiles=None):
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
            options = {"provisional_profiles": provisional_profiles} if provisional_profiles else {}
            runners[backend] = prepare(directory / backend, arguments, calibration=calibration,
                                       run_directory=directory, **options)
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
    release_failed = (previous.get("pgo_refresh") or {}).get("release_qualification") == "failed"
    if (previous["status"] == "passed") != (all_passed and not release_failed):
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
        row.update(status=status, result=result)
    except KeyboardInterrupt:
        row["status"] = "interrupted"
        raise
    except (*CASE_ERRORS, KeyError, TypeError) as error:
        row.update(status="failed", reason=str(error))
    finally:
        row["finished_ns"] = time.monotonic_ns()
        print(f"[{row['status'].upper()}] {case.id}", flush=True)


def native_profile(case, result):
    inputs = (result or {}).get("inputs")
    if not isinstance(inputs, dict):
        return None
    artifact = inputs.get("artifact")
    if not isinstance(artifact, dict):
        return None
    if case.id == MIXED_BROWSER:
        artifact = artifact.get("native_support")
        if not isinstance(artifact, dict):
            return None
    elif case.platform != "native":
        return None
    profile = artifact.get("pgo")
    if not isinstance(profile, dict):
        return None
    digest = profile.get("profile_sha256")
    settings = profile.get("settings")
    if (profile.get("mode") == "profile-use" and isinstance(digest, str) and SHA256.fullmatch(digest)
            and isinstance(settings, dict) and settings.get("target") and settings.get("compiler")):
        return profile
    return None


def slow_native_groups(cases, rows):
    """Use only the comparison records produced after workload and reference validation."""
    groups = {}
    for case, row in zip(cases, rows):
        if case.platform != "native" or row["status"] != "failed":
            continue
        result = row.get("result") or {}
        profile = native_profile(case, result)
        reference = result.get("reference")
        if profile is None or not isinstance(reference, dict) or not isinstance(result.get("peak"), dict):
            continue
        if case.backend == "fps":
            minimum = (result.get("comparison") or {}).get("minimum_fps")
            measured = result["peak"].get("fps")
            slow = (reference.get("approved") is True
                    and valid_digest(reference.get("file_sha256"))
                    and positive_number(measured) and positive_number(minimum) and measured < minimum)
        else:
            slow = component_slow(case.id, result, reference)
        if slow:
            digest = profile["profile_sha256"]
            settings = profile["settings"]
            group = groups.setdefault(digest, {
                "profile_sha256": digest, "target": settings["target"], "compiler": settings["compiler"],
                "cases": [],
            })
            if group["target"] != settings["target"] or group["compiler"] != settings["compiler"]:
                raise ValueError(f"Native profile {digest} has ambiguous target or compiler settings for refresh.")
            group["cases"].append(case.id)
    return groups


def valid_digest(value):
    return isinstance(value, str) and SHA256.fullmatch(value) is not None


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


def train_native_profile(root, directory, group, candidate):
    from native_pgo_training import train

    return train(root, directory, group, candidate)


def refresh_profiles(root, current, index, groups, report, validate_candidate, *, allow_training):
    key = sha256(json.dumps({"source": current, "index_sha256": index}, sort_keys=True).encode()).hexdigest()
    directory = root / REFRESH_DIRECTORY / key
    receipt = directory / "attempt.json"
    new_attempt = False
    if allow_training:
        directory.parent.mkdir(parents=True, exist_ok=True)
        try:
            directory.mkdir()
            new_attempt = True
        except FileExistsError:
            pass
    if new_attempt:
        attempt = {"schema": 1, "candidate_sha256": key, "candidate_index_sha256": index,
                   "status": "training", "triggers": list(groups.values()), "profiles": []}
        report.update(attempt, recovered=False)
        publish_report(attempt, receipt)
        try:
            for digest, group in groups.items():
                validate_candidate("native PGO training")
                trained = train_native_profile(root, directory / digest, group, current)
                validate_candidate("native PGO training")
                attempt["profiles"].append(trained)
            attempt["status"] = "trained"
        except KeyboardInterrupt:
            attempt["status"] = "interrupted"
            raise
        except (*CASE_ERRORS, AttributeError, KeyError, TypeError) as error:
            attempt.update(status="incomplete", reason=str(error))
            raise
        finally:
            report.update(attempt)
            publish_report(attempt, receipt)
    else:
        try:
            attempt, _ = read_document(receipt)
        except FileNotFoundError:
            raise ValueError("No completed native PGO training receipt is available for this candidate.") from None
        if (attempt.get("schema") != 1 or attempt.get("candidate_sha256") != key
                or attempt.get("candidate_index_sha256") != index):
            raise ValueError("The previous native PGO refresh receipt has no matching candidate.")
        report.update(attempt, recovered=True)
        if attempt.get("status") != "trained":
            raise ValueError("The previous native PGO refresh for this candidate did not complete.")

    provisional = {}
    for trained in attempt["profiles"]:
        active = trained["active_sha256"]
        replacement = trained["provisional"]
        if (not valid_digest(active) or trained["candidate"] != current or not valid_digest(replacement["sha256"])
                or active in provisional or type(replacement["size"]) is not int or replacement["size"] <= 0):
            raise ValueError("The training report has a missing or invalid provisional profile.")
        path = (root / replacement["path"]).resolve()
        if not path.is_relative_to(directory) or replacement["sha256"] == active:
            raise ValueError("Training did not produce a new, isolated native PGO profile.")
        provisional[active] = ProvisionalProfile(path, replacement["sha256"], replacement["size"])
    if not groups.keys() <= provisional.keys():
        raise ValueError("The candidate's previous native PGO refresh lacked a group with a current slowdown.")
    return provisional


def measure_batch(cases, rows, runners, preparation, prior, changes, calibration, report, *,
                  require_profiles=False):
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
        if (require_profiles and (case.platform == "native" or case.id == MIXED_BROWSER)
                and recorded_observations(case, row) is not None and native_profile(case, row.get("result")) is None):
            invalidate_row(row, "The benchmark result lacks qualified native PGO provenance.")


def outcome(report, expected):
    for row in report["cases"]:
        if row["status"] != expected:
            reason = row.get("reason") or row.get("result", {}).get("reason")
            report["reason"] = f"{row['id']} did not pass" + (f": {reason}" if reason else "")
            report["status"] = "failed"
            return
    report.pop("reason", None)
    report["status"] = expected


def recheck_required(case, row, provisional):
    profile = native_profile(case, row.get("result"))
    if profile is not None:
        return profile["profile_sha256"] in provisional
    return (case.platform == "native" or case.id == MIXED_BROWSER) and row["status"] != "passed"


def invalidate_row(row, reason):
    row.update(status="unverified", reason=reason)
    if "result" in row:
        row["result"] = {**row["result"], "verdict": "unverified", "reason": reason}


def validate_recheck(cases, rows, prior, provisional):
    for case, row, earlier in zip(cases, rows, prior, strict=True):
        if recorded_observations(case, row) is None:
            continue
        if recheck_required(case, earlier, provisional):
            after = native_profile(case, row["result"])
            before = native_profile(case, earlier.get("result"))
            if after is None or (before is not None and (
                    before["settings"] != after["settings"]
                    or provisional[before["profile_sha256"]].sha256 != after["profile_sha256"])):
                invalidate_row(row, "The recheck did not prove use of the required provisional native profile.")
                continue
        first_reference = (earlier.get("result") or {}).get("reference")
        if (isinstance(first_reference, dict) and row["status"] in {"passed", "failed"}
                and row["result"].get("reference") != first_reference):
            invalidate_row(row, "The approved reference changed between the two measurements.")


def qualify_native_release(root, directory, cases, report, provisional, validate_candidate):
    from tools.native_release import NATIVE_BINARY, build_native

    refresh = report["pgo_refresh"]
    refresh.update(release_qualification="failed", native_release_builds=[])
    measured = [native_profile(case, row["result"]) for case, row in zip(cases, report["cases"])]
    for trained in refresh["profiles"]:
        digest = trained["provisional"]["sha256"]
        verified = [profile["settings"] for profile in measured
                    if profile is not None and profile["profile_sha256"] == digest]
        for settings in trained["qualified_builds"]:
            if settings in verified:
                continue
            artifact = settings["artifact"]
            if (artifact["package"], artifact["kind"], artifact["name"], artifact["cargo_profile"]) != (
                    "gui", "bin", NATIVE_BINARY, "release"):
                raise ValueError(f"No provisional release check covers {artifact['package']}/{artifact['name']}.")
            validate_candidate("native release qualification")
            build_dir = directory / f"native-release-{len(refresh['native_release_builds'])}"
            build_dir.mkdir()
            receipt = build_dir / "artifact.json"
            executable = build_native(root, target=settings["target"], features=artifact["features"],
                                      record_destination=receipt, provisional_profiles=provisional,
                                      target_dir=build_dir / "target")
            validate_candidate("native release qualification")
            record, _ = read_document(receipt)
            identity = reference(root, executable)
            if (record.get("settings") != settings or record.get("profile_sha256") != digest
                    or record.get("artifact_sha256") != identity["sha256"]
                    or not executable.is_relative_to(build_dir)):
                raise ValueError("The release artifact does not prove use of the required provisional profile.")
            refresh["native_release_builds"].append({"settings": settings, "profile_sha256": digest,
                                                     "executable": identity, "record": reference(root, receipt)})
    refresh["release_qualification"] = "passed"


def pgo_followup(root, directory, path, cases, report, validate_candidate, *, diagnostic):
    current = report["source"]
    index = report.get("candidate_index_sha256")
    if index is None:
        raise ValueError("Native PGO recovery requires passed ordinary commit results.")
    previous, checksum = read_acceptance(path, [case.selection() for case in cases])
    if previous["status"] != "failed" or "pgo_refresh" in previous:
        raise ValueError("Native PGO recovery requires the failed initial performance report.")
    if (previous["source"] != current or previous.get("candidate_index_sha256") != index
            or previous.get("ordinary") != report["ordinary"]):
        raise ValueError("The initial performance report has no matching source, index and ordinary results.")

    prior = previous["cases"]
    groups = slow_native_groups(cases, prior)
    if not groups:
        raise ValueError("The initial performance report has no valid native slowdowns.")
    original = {"path": locator(root, path), "sha256": checksum}
    if diagnostic:
        slow = {case_id for group in groups.values() for case_id in group["cases"]}
        selected = [(case, row) for case, row in zip(cases, prior, strict=True) if case.id in slow]
        cases, prior = zip(*selected)
        report["selection"] = [case.selection() for case in cases]
        print("[INFO] Native PGO targeted recheck: " + ", ".join(case.id for case in cases), flush=True)
    else:
        report["reuse"] = {"report": original, "source_revision": current["revision"], "changes": {}}
    report["cases"] = [{**entry, "status": "pending"} for entry in report["selection"]]
    report["first_pass"] = {"report": original, "status": previous["status"], "cases": prior}
    refresh = report["pgo_refresh"] = {"status": "pending", "triggers": list(groups.values())}
    try:
        provisional = refresh_profiles(root, current, index, groups, refresh, validate_candidate,
                                       allow_training=diagnostic)
        runners = prepare_backends(directory, cases, False, report, provisional_profiles=provisional)
        validate_candidate("provisional benchmark preparation")
        observations = [None] * len(cases) if diagnostic else prior
        measure_batch(cases, report["cases"], runners, report["preparation"], observations, {}, False, report,
                      require_profiles=True)
        validate_candidate("performance recheck")
        validate_recheck(cases, report["cases"], prior, provisional)
        outcome(report, "passed")
        if not diagnostic and report["status"] == "passed":
            qualify_native_release(root, directory, cases, report, provisional, validate_candidate)
        refresh["status"] = report["status"]
    except KeyboardInterrupt:
        refresh["status"] = "interrupted"
        raise
    except (*CASE_ERRORS, AttributeError, KeyError, TypeError) as error:
        refresh.update(status="failed", reason=str(error))
        raise


def run(root, parent, cases, *, calibration=False, ordinary=None, candidate=None, reuse=None,
        recheck_pgo=None, verify_pgo=None, blocked=None):
    """Keep the original results and publish a new aggregate outcome for this attempt."""
    parent = parent or root / ".agent/tmp/verification"
    runs = parent / RESULTS_FOLDER
    runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(dir=runs, prefix="run-"))
    outputs = (*ordinary_outputs(parent), runs)
    selection = [case.selection() for case in cases] if recheck_pgo is None else []
    rows = [{**entry, "status": "pending"} for entry in selection]
    mode = "pgo-recheck" if recheck_pgo is not None else "calibration" if calibration else "acceptance"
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

            if recheck_pgo is not None or verify_pgo is not None:
                pgo_followup(root, directory, recheck_pgo or verify_pgo, cases, report, validate_candidate,
                             diagnostic=recheck_pgo is not None)
            else:
                runners = prepare_backends(directory, cases, calibration, report)
                validate_candidate("benchmark preparation", invalidate=False)
                measure_batch(cases, rows, runners, report["preparation"], prior, changes, calibration, report,
                              require_profiles=index is not None)
                validate_candidate("performance verification")
                outcome(report, expected)

                if index is not None and report["status"] == "failed":
                    groups = slow_native_groups(cases, rows)
                    slow = {case_id for group in groups.values() for case_id in group["cases"]}
                    report["native_slowdowns"] = [case.id for case in cases if case.id in slow]
                    if slow:
                        print("[INFO] Valid native slowdowns: " + ", ".join(report["native_slowdowns"]), flush=True)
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

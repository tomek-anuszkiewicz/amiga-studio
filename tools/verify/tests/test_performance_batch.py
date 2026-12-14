"""Protect the completion handoff and aggregate timing without real benchmarks."""

import contextlib
from hashlib import sha256
import io
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from git_fixtures import restore_repository
sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.artifacts.tests.test_verification_case_report import ignore_archive

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import commands
import commit_handoff
import component_performance
import native_pgo_promote
import native_pgo_training
import performance_batch
import verify
from fps import peak, reference, runner
from fps.contracts.fixtures import mixed_engine, prepared_with, trace
from fps.selection import CASES as FPS_CASES
from tools.repository import git


FPS_IDS = tuple(case.id for case in FPS_CASES)
COMPONENT_IDS = tuple(component_performance.CASES)
ALL_IDS = FPS_IDS + COMPONENT_IDS
NATIVE_FPS_IDS = tuple(case.id for case in FPS_CASES if case.platform == "native")
PROFILE_DEPENDENT_IDS = tuple(case for case in ALL_IDS
                              if case in NATIVE_FPS_IDS + COMPONENT_IDS or case == "MX-FPS-03")
ACTIVE_PROFILE = "1" * 64
PROVISIONAL_PROFILE = "2" * 64
PROFILE_SETTINGS = {"target": "fixture-native", "compiler": {"release": "fixture"}}
RELEASE_SETTINGS = {**PROFILE_SETTINGS, "artifact": {
    "package": "gui", "kind": "bin", "name": "amiga-studio", "cargo_profile": "release", "features": [],
}}
ORDINARY = ["commit", "--no-coverage", "--ordinary-only"]
FINAL = ["commit", "--no-coverage", "--performance-only"]


class Benchmarks:
    def __init__(self, events):
        self.events = events
        self.active = set()
        self.artifact = {}
        self.failure = None
        self.preparation_error = None
        self.during_preparation = None
        self.during_case = None
        self.compare_result = None
        self.recheck_failure = None

    def module(self, name):
        def prepare(directory, cases, *, calibration, run_directory, provisional_profiles=None):
            if directory.parent != run_directory:
                raise AssertionError("Preparation must share the selected aggregate run directory")
            profile = PROVISIONAL_PROFILE if provisional_profiles else ACTIVE_PROFILE
            if provisional_profiles is not None:
                if set(provisional_profiles) != {ACTIVE_PROFILE}:
                    raise AssertionError("Recheck must replace exactly the affected profile")
                self.events.append(("provisional", name))
            self.events.append(("prepare begin", name))
            if self.preparation_error and name == "component":
                raise ValueError(self.preparation_error)
            if self.during_preparation and name == "component":
                self.during_preparation()
            self.events.append(("prepare end", name))
            return SimpleNamespace(
                evidence_inputs=lambda case: self.inputs(case, profile),
                run_case=lambda case: self.run(case, calibration, profile),
                compare_case=self.compare,
            )
        return SimpleNamespace(prepare=prepare)

    def inputs(self, case, profile=ACTIVE_PROFILE):
        case_id = case if isinstance(case, str) else case.id
        inputs = {"artifact_sha256": self.artifact.get(case_id, "a" * 64), "protocol": 1}
        if case_id in PROFILE_DEPENDENT_IDS:
            provenance = {"mode": "profile-use", "profile_sha256": profile, "settings": PROFILE_SETTINGS}
            artifact = {"sha256": profile, "pgo": provenance}
            inputs["artifact"] = {"native_support": artifact} if case_id == "MX-FPS-03" else artifact
        return inputs

    def run(self, case, calibration, profile=ACTIVE_PROFILE):
        case_id = case if isinstance(case, str) else case.id
        self.events.append(("timing begin", case_id))
        if self.active:
            raise AssertionError(f"Overlapping timing: {self.active} and {case_id}")
        self.active.add(case_id)
        try:
            if self.during_case:
                self.during_case()
            failure = self.recheck_failure if profile == PROVISIONAL_PROFILE else self.failure
            if failure and case_id == failure[0]:
                if isinstance(failure[1], dict):
                    return {"case_id": case_id, "inputs": self.inputs(case, profile), **failure[1]}
                raise failure[1]
            return {"case_id": case_id, "inputs": self.inputs(case, profile),
                    "verdict": "measured" if calibration else "passed", "raw": [0, 1000000000],
                    "reference": "original comparison", "functional_checks": "passed"}
        finally:
            self.active.remove(case_id)
            self.events.append(("timing end", case_id))

    def compare(self, case, prior):
        self.events.append(("compare", prior["case_id"]))
        if prior.get("raw") != [0, 1000000000]:
            raise ValueError("Missing or invalid raw observations")
        if self.compare_result:
            return {**prior, "verdict": "passed", "reference": self.compare_result}
        return prior


class PerformanceBatchTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        restore_repository("empty", self.root)
        ignore_archive(self.root)
        for _, name, _ in commands.PYTHON_SUITES:
            (self.root / name).mkdir(parents=True, exist_ok=True)
        self.write("crates/cpu_tests/tests/test_singlestep.rs", "reference vector harness")
        self.write("crates/cpu_tests/tests/test_singlestep_overrides.rs", "ordinary harness")
        self.write("Obsidian/Amiga/Design/example.md", "# Example\n\nBody.\n")
        git(self.root, "add", ".")
        git(self.root, "commit", "--quiet", "-m", "Record verification fixture")
        self.results = self.root / ".agent/tmp/profiles"
        self.events = []
        self.benchmarks = Benchmarks(self.events)
        self.enterContext(patch.object(verify, "REPO_ROOT", self.root))
        self.enterContext(patch.object(commands, "REPO_ROOT", self.root))
        self.enterContext(patch.dict(sys.modules, {"fps.peak": self.benchmarks.module("fps"),
                                                   "component_performance_peak": self.benchmarks.module("component")}))
        self.commands = self.enterContext(patch.object(verify, "execute_command", side_effect=self.execute))

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
        return path

    def execute(self, command, overrides, **options):
        self.events.append(("ordinary", command))
        if "tools/verify/coverage_report.py" in command:
            run = Path(command[command.index("--run-dir") + 1])
            for name in commit_handoff.COVERAGE_FILES:
                content = '{"data":[{}]}\n' if name.endswith(".json") else "# Ordinary Rust coverage gaps\n"
                (run / name).write_text(content, encoding="utf-8")
        return 0, "completed", 0.125

    def invoke(self, arguments, code, directory=None):
        directory = directory or self.results
        with contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(verify.main([*arguments, "--results-dir", str(directory)]), code, output.getvalue())
        self.output = output.getvalue()
        for line in self.output.splitlines():
            if line.startswith("[INFO] Performance report: "):
                path = self.root / line.removeprefix("[INFO] Performance report: ")
                return path, json.loads(path.read_text(encoding="utf-8"))
        self.assertIn("[PENDING] Performance batch", self.output)
        return None, None

    def assert_no_benchmarks(self):
        calls = [call for call in self.events if call[0] != "ordinary"]
        self.assertEqual(calls, [])

    def test_timing_waits_for_optional_workflow_checks_and_all_preparations(self):
        self.invoke(ORDINARY, 0)
        self.assert_no_benchmarks()
        self.assertTrue(any("tools/telemetry/tests" in command for _, command in self.events))
        self.assertIn("tools/skills/tests", self.events[-1][1])
        receipt = self.results / commit_handoff.RECEIPT
        self.assertEqual(json.loads(receipt.read_text(encoding="utf-8"))["status"], "passed")
        self.events.extend([("milestone", "passed"), ("review", "passed"), ("repair check", "passed")])
        _, report = self.invoke(FINAL, 0)
        start = self.events.index(("timing begin", ALL_IDS[0]))
        self.assertEqual(self.events[start - 5:start], [
            ("repair check", "passed"), ("prepare begin", "fps"), ("prepare end", "fps"),
            ("prepare begin", "component"), ("prepare end", "component"),
        ])
        self.assertEqual(self.events[start:], [
            (action, case) for case in ALL_IDS for action in ("timing begin", "timing end")
        ])
        self.assertEqual(len(report["cases"]), 71)
        self.assertEqual(report["status"], "passed")
        self.assertEqual(report["pending"], [])
        self.assertLessEqual(report["preparation"][-1]["finished_ns"], report["cases"][0]["started_ns"])
        self.assertTrue(all(left["finished_ns"] <= right["started_ns"]
                            for left, right in zip(report["cases"], report["cases"][1:])))

    def test_ordinary_failure_defers_all_cases_and_keeps_later_independent_checks(self):
        failures = (
            ([], "fmt", False), ([], "tools/verify/check/check_clippy_policy.py", False),
            ([], "tools/app.py", False), (["--no-coverage"], "nextest", True),
            ([], "export", True), ([], "test_singlestep_overrides", True),
            ([], "tools/telemetry/tests", False),
        )
        for flags, failing, last_runs in failures:
            with self.subTest(failing=failing):
                self.events.clear()

                def fail(command, overrides, **options):
                    if failing in command:
                        self.events.append(("ordinary", command))
                        return 1, "failed prerequisite", 0.125
                    return self.execute(command, overrides, **options)

                self.commands.side_effect = fail
                _, report = self.invoke(["commit", *flags], 1)
                self.assert_no_benchmarks()
                self.assertEqual(report["status"], "pending")
                self.assertEqual(report["pending"], list(ALL_IDS))
                self.assertTrue(any(failing in command for _, command in self.events))
                if last_runs:
                    self.assertTrue(any("tools/telemetry/tests" in command for _, command in self.events))
                    self.assertIn("tools/skills/tests", self.events[-1][1])

    def test_coverage_allocation_and_missing_export_prevent_timing(self):
        with patch.object(verify, "allocate_coverage_run", side_effect=OSError("cannot allocate")):
            _, report = self.invoke(["commit"], 1)
        self.assertEqual(report["pending"], list(ALL_IDS))
        self.assertTrue(any("tools/telemetry/tests" in command for _, command in self.events))
        self.assertIn("tools/skills/tests", self.events[-1][1])
        self.assert_no_benchmarks()
        self.events.clear()
        self.commands.side_effect = lambda *args, **kwargs: (0, "claimed success", 0.125)
        _, report = self.invoke(["commit"], 1)
        self.assertEqual(report["pending"], list(ALL_IDS))
        self.assert_no_benchmarks()

    def test_final_handoff_rejects_missing_interrupted_invalid_and_stale_results(self):
        _, missing = self.invoke(FINAL, 1)
        self.assertEqual(missing["status"], "pending")
        self.commands.side_effect = KeyboardInterrupt
        self.invoke(ORDINARY, 130)
        _, interrupted = self.invoke(FINAL, 1)
        self.assertEqual(interrupted["status"], "pending")
        self.commands.side_effect = self.execute
        self.invoke(ORDINARY, 0)
        latest = self.results / commit_handoff.RECEIPT
        pointer = json.loads(latest.read_text(encoding="utf-8"))
        result = self.root / pointer["result"]["path"]
        record = json.loads(result.read_text(encoding="utf-8"))
        record["checks"].pop()
        result.write_text(json.dumps(record), encoding="utf-8")
        pointer["result"]["sha256"] = sha256(result.read_bytes()).hexdigest()
        latest.write_text(json.dumps(pointer), encoding="utf-8")
        _, invalid = self.invoke(FINAL, 1)
        self.assertIn("every required check", invalid["reason"])
        self.invoke(ORDINARY, 0)
        self.write("crates/cpu_tests/tests/test_singlestep_overrides.rs", "changed source")
        _, stale = self.invoke(FINAL, 1)
        self.assertIn("changed after ordinary verification", stale["reason"])
        self.assert_no_benchmarks()

    def test_preparation_failure_leaves_other_backend_runnable_and_user_interrupt_stops(self):
        self.invoke(ORDINARY, 0)
        for reason in ("ROM missing", "assembler unavailable", "browser unavailable", "benchmark build failed"):
            with self.subTest(reason=reason):
                self.benchmarks.preparation_error = reason
                self.events.clear()
                _, report = self.invoke(FINAL, 1)
                self.assertEqual(report["status"], "failed")
                self.assertEqual(report["pending"], [])
                self.assertTrue(all(row["status"] == "passed" for row in report["cases"][:len(FPS_IDS)]))
                self.assertTrue(all(row["status"] == "unverified" for row in report["cases"][len(FPS_IDS):]))
                self.assertIn(reason, report["reason"])
                self.assertEqual(self.events[:3], [("prepare begin", "fps"), ("prepare end", "fps"),
                                                  ("prepare begin", "component")])
                self.assertEqual([case for action, case in self.events if action == "timing begin"], list(FPS_IDS))
        self.benchmarks.preparation_error = None
        self.benchmarks.failure = (ALL_IDS[2], KeyboardInterrupt())
        self.events.clear()
        _, report = self.invoke(FINAL, 130)
        self.assertEqual([row["status"] for row in report["cases"][:4]],
                         ["passed", "passed", "interrupted", "pending"])
        self.assertEqual(report["pending"], list(ALL_IDS[3:]))
        self.assertEqual(self.events[-1], ("timing end", ALL_IDS[2]))
        self.assertEqual(self.benchmarks.active, set())

    def test_calibration_keeps_measuring_independent_cases_after_a_workload_failure(self):
        self.benchmarks.failure = (ALL_IDS[2], ValueError("incorrect workload"))
        diagnostic = ["bench", "all", "measure"]
        first, report = self.invoke(diagnostic, 1)
        self.assertEqual(report["mode"], "calibration")
        self.assertEqual(report["cases"][2]["status"], "failed")
        self.assertEqual(report["cases"][-1]["status"], "measured")
        self.assertEqual(report["pending"], [])
        self.benchmarks.failure = None
        second, report = self.invoke(diagnostic, 0)
        self.assertNotEqual(first.parent, second.parent)
        self.assertEqual(report["status"], "measured")
        self.assertTrue(first.exists())

    def test_failed_or_unverified_acceptance_keeps_running_independent_cases(self):
        self.invoke(ORDINARY, 0)
        for verdict, reason in (("unverified", "Game boot mode differs from the reference"),
                                ("failed", "Peak FPS outside the approved band")):
            with self.subTest(verdict=verdict):
                self.benchmarks.failure = ("MX-FPS-02", {"verdict": verdict, "reason": reason})
                _, report = self.invoke(FINAL, 1)
                self.assertEqual(report["status"], "failed")
                self.assertEqual(report["cases"][1]["status"], verdict)
                self.assertEqual(report["cases"][1]["result"]["reason"], reason)
                self.assertIn(reason, report["reason"])
                self.assertEqual(report["pending"], [])
                self.assertEqual(report["cases"][-1]["status"], "passed")

    def test_standalone_and_completion_measure_the_same_timestamps_once(self):
        item = FPS_CASES[0]

        def prepare(directory, cases, *, calibration=False, run_directory=None):
            self.assertEqual(tuple(cases), (item,))
            self.assertFalse(calibration)
            directory.mkdir(parents=True, exist_ok=True)
            sample = prepared_with((item,), directory, references={})
            sample.references[item.id] = {
                "approved": True, "approval": "fixture approval", "fps": 200,
                "unit": "fields/s", "tolerance": 0.05, "runtime": {},
                "inputs": reference.compatibility(sample.evidence_inputs(item)),
            }
            return sample

        raw = mixed_engine(rate=150)
        first_half = trace(rate=100, seconds=12)
        last_field, midpoint = first_half[-1]
        second_half = trace(rate=200, seconds=12, start=last_field)[1:]
        raw["field_boundaries_ns"] = first_half + [[field, midpoint + elapsed] for field, elapsed in second_half]
        with (patch.dict(sys.modules, {"fps.peak": peak}),
              patch.object(peak, "prepare", side_effect=prepare),
              patch.object(peak.Prepared, "verify_inputs"),
              patch.object(peak.Prepared, "native_measurement", return_value=raw) as measure,
              contextlib.redirect_stdout(io.StringIO())):
            self.assertEqual(runner.run((item,), self.results, check=True), 0)
            measure.assert_called_once()
            code, _, completion = performance_batch.run(
                self.root, self.results, performance_batch.select_batch(("case", item.id)),
            )
        self.assertEqual(code, 0)
        standalone, = (self.results / "fps").glob("run-*/fps.json")
        focused, = json.loads(standalone.read_text(encoding="utf-8"))["cases"]
        completed, = completion["cases"]
        self.assertEqual((focused["peak"]["fps"], completed["result"]["peak"]["fps"]), (200, 200))
        self.assertEqual((focused["raw"], completed["result"]["raw"]), (raw, raw))
        self.assertEqual(measure.call_count, 2)

    def test_formatting_refreshes_ordinary_checks_and_reuses_all_measurements(self):
        self.invoke(ORDINARY, 0)
        original, _ = self.invoke(FINAL, 0)
        checksum = sha256(original.read_bytes()).hexdigest()
        self.write("Obsidian/Amiga/Design/example.md", "# Example\n\nBody.\n\n")
        self.events.clear()
        self.invoke(ORDINARY, 0)
        self.assertEqual(self.events, [("ordinary", [sys.executable,
                          "tools/verify/check/check_obsidian_frontmatter.py"])])
        self.events.clear()
        _, report = self.invoke([*FINAL, "--reuse-performance", str(original)], 0)
        self.assertEqual([case for action, case in self.events if action == "compare"], list(ALL_IDS))
        self.assertFalse(any(action == "timing begin" for action, _ in self.events))
        self.assertEqual(report["reuse"]["report"]["sha256"], checksum)
        self.assertEqual(list(report["reuse"]["changes"]), ["Obsidian/Amiga/Design/example.md"])
        self.assertEqual([row["origin"] for row in report["cases"]], ["reused"] * 71)
        self.assertEqual(sha256(original.read_bytes()).hexdigest(), checksum)

    def test_developer_guide_changes_keep_measurements_and_embedded_help_changes_reopen_them(self):
        self.write("docs/developers.md", "The developer guide.\n")
        self.write("docs/game-library.md", "The in-app Library help.\n")
        self.invoke(ORDINARY, 0)
        original, _ = self.invoke(FINAL, 0)

        self.write("docs/developers.md", "Updated developer workflow.\n")
        self.events.clear()
        _, stale = self.invoke([*FINAL, "--reuse-performance", str(original)], 1)
        self.assertIn("changed after ordinary verification", stale["reason"])
        self.assert_no_benchmarks()

        self.invoke(ORDINARY, 0)
        self.events.clear()
        _, report = self.invoke([*FINAL, "--reuse-performance", str(original)], 0)
        self.assertEqual([case for action, case in self.events if action == "compare"], list(ALL_IDS))
        self.assertFalse(any(action == "timing begin" for action, _ in self.events))
        self.assertEqual(list(report["reuse"]["changes"]), ["docs/developers.md"])

        self.write("docs/game-library.md", "The revised in-app Library help.\n")
        self.invoke(ORDINARY, 0)
        self.events.clear()
        self.invoke([*FINAL, "--reuse-performance", str(original)], 0)
        self.assertEqual([case for action, case in self.events if action == "timing begin"], list(ALL_IDS))

    def test_batch_remeasures_a_short_fps_trace_and_rejects_corrupted_boundaries(self):
        item = FPS_CASES[0]
        cases = performance_batch.select_batch(("case", item.id))

        def prepare(directory, cases, *, calibration=False, run_directory=None):
            sample = prepared_with(cases, directory, references={})
            sample.references[item.id] = {
                "approved": True, "approval": "fixture approval", "fps": 100,
                "unit": "fields/s", "tolerance": 0.05, "runtime": {},
                "inputs": reference.compatibility(sample.evidence_inputs(item)),
            }
            return sample

        raw = mixed_engine()
        with (patch.dict(sys.modules, {"fps.peak": peak}),
              patch.object(peak, "prepare", side_effect=prepare),
              patch.object(peak.Prepared, "verify_inputs"),
              patch.object(peak.Prepared, "native_measurement", return_value=raw) as measure,
              contextlib.redirect_stdout(io.StringIO())):
            code, original, _ = performance_batch.run(self.root, self.results, cases)
            self.assertEqual(code, 0)
            measure.assert_called_once()
            report = json.loads(original.read_bytes())
            retained = report["cases"][0]["result"]["raw"]
            points = retained["field_boundaries_ns"]
            del points[-1]
            short = self.write(".agent/tmp/short-fps.json", json.dumps(report))
            code, _, retry = performance_batch.run(self.root, self.results, cases, reuse=short)
            self.assertEqual(code, 0)
            self.assertEqual(measure.call_count, 2)
            row, = retry["cases"]
            self.assertEqual((row["origin"], row["status"]), ("measured", "passed"))
            self.assertIn("ended before 24 seconds", row["reuse_failure"]["reason"])
            self.assertEqual(row["result"]["raw"], raw)

            points[1][0] += 1
            for boundaries, reason in ((points, "skips a completed field"),
                                       ([None], "Unreadable completed-field boundary"),
                                       ([[0, 1]], "The initial completed-field boundary is missing")):
                with self.subTest(reason=reason):
                    retained["field_boundaries_ns"] = boundaries
                    corrupt = self.write(".agent/tmp/corrupt-fps.json", json.dumps(report))
                    code, _, rejected = performance_batch.run(self.root, self.results, cases, reuse=corrupt)
                    self.assertEqual(code, 1)
                    self.assertEqual(measure.call_count, 2)
                    row, = rejected["cases"]
                    self.assertEqual((row["origin"], row["status"]), ("reused", "failed"))
                    self.assertIn(reason, row["result"]["reason"])

    def test_reference_changes_compare_again_and_artifact_changes_measure_again(self):
        self.invoke(ORDINARY, 0)
        original, _ = self.invoke(FINAL, 0)
        self.write("benchmarks/component_performance_reference.json", "{}")
        self.benchmarks.compare_result = "updated comparison"
        self.benchmarks.artifact[COMPONENT_IDS[0]] = "b" * 64
        self.invoke(ORDINARY, 0)
        self.events.clear()
        _, report = self.invoke([*FINAL, "--reuse-performance", str(original)], 0)
        self.assertEqual([case for action, case in self.events if action == "timing begin"], [COMPONENT_IDS[0]])
        self.assertEqual(report["cases"][0]["result"]["reference"], "updated comparison")
        self.assertTrue(all(row["origin"] == "reused" for row in report["cases"] if row["id"] != COMPONENT_IDS[0]))

    def test_partial_batch_keeps_incompatible_reference_evidence_through_formatting_and_reference_change(self):
        case_id = FPS_IDS[0]
        reason = "The approved reference inputs are incompatible"
        self.benchmarks.failure = (case_id, {
            "verdict": "unverified", "reason": reason, "raw": [0, 1000000000], "peak": {"fps": 100},
            "reference": "incompatible reference",
        })
        self.invoke(ORDINARY, 0)
        original, report = self.invoke(FINAL, 1)
        original_checksum = sha256(original.read_bytes()).hexdigest()
        self.assertEqual(report["pending"], [])
        self.assertEqual(report["cases"][0]["status"], "unverified")

        self.write("Obsidian/Amiga/Design/example.md", "# Example\n\nBody.\n\n")
        self.invoke(ORDINARY, 0)
        self.events.clear()
        formatted, pending = self.invoke([*FINAL, "--reuse-performance", str(original)], 1)
        self.assertEqual([case for action, case in self.events if action == "compare"], list(ALL_IDS))
        self.assertFalse(any(action == "timing begin" for action, _ in self.events))
        self.assertEqual(pending["reuse"]["report"]["sha256"], original_checksum)
        self.assertEqual(pending["cases"][0]["origin"], "reused")
        self.assertEqual(pending["cases"][0]["result"], report["cases"][0]["result"])
        self.assertEqual(pending["reason"], f"{case_id} did not pass: {reason}")

        self.write("benchmarks/mixed_load_fps_reference.json", "{}")
        self.invoke(ORDINARY, 0)
        self.events.clear()
        self.benchmarks.compare_result = "approved compatible reference"
        _, refreshed = self.invoke([*FINAL, "--reuse-performance", str(formatted)], 0)
        self.assertEqual([case for action, case in self.events if action == "compare"], list(ALL_IDS))
        self.assertFalse(any(action == "timing begin" for action, _ in self.events))
        self.assertEqual(refreshed["reuse"]["report"]["sha256"], sha256(formatted.read_bytes()).hexdigest())
        self.assertEqual(refreshed["cases"][0]["result"]["reference"], "approved compatible reference")
        self.assertEqual(refreshed["cases"][0]["result"]["raw"], report["cases"][0]["result"]["raw"])
        self.assertEqual(sha256(original.read_bytes()).hexdigest(), original_checksum)

    def test_partial_batch_times_only_the_case_without_a_valid_observation(self):
        interrupted_trace = FPS_IDS[2]
        self.benchmarks.failure = (interrupted_trace, {
            "verdict": "failed", "reason": "Incomplete trace", "raw": [0], "peak": None,
        })
        self.invoke(ORDINARY, 0)
        original, report = self.invoke(FINAL, 1)
        self.assertEqual(report["pending"], [])
        self.assertEqual(report["cases"][2]["status"], "failed")

        self.benchmarks.failure = None
        self.events.clear()
        _, retry = self.invoke([*FINAL, "--reuse-performance", str(original)], 0)
        self.assertEqual([case for action, case in self.events if action == "timing begin"], [interrupted_trace])
        self.assertEqual([case for action, case in self.events if action == "compare"],
                         [case for case in ALL_IDS if case != interrupted_trace])
        self.assertEqual(retry["cases"][2]["origin"], "measured")
        self.assertEqual(retry["cases"][2]["result"]["raw"], [0, 1000000000])

    def test_partial_batch_resumes_cases_from_a_previously_unavailable_backend(self):
        self.benchmarks.preparation_error = "Component target unavailable"
        self.invoke(ORDINARY, 0)
        original, report = self.invoke(FINAL, 1)
        self.assertEqual(report["pending"], [])
        self.assertTrue(all(row["status"] == "unverified" and "result" not in row
                            for row in report["cases"][len(FPS_IDS):]))

        self.benchmarks.preparation_error = None
        self.events.clear()
        _, retry = self.invoke([*FINAL, "--reuse-performance", str(original)], 0)
        self.assertEqual([case for action, case in self.events if action == "compare"], list(FPS_IDS))
        self.assertEqual([case for action, case in self.events if action == "timing begin"], list(COMPONENT_IDS))
        self.assertEqual([row["origin"] for row in retry["cases"]],
                         ["reused"] * len(FPS_IDS) + ["measured"] * len(COMPONENT_IDS))

    def test_comparison_failure_can_be_retested_with_complete_raw_evidence(self):
        self.invoke(ORDINARY, 0)
        # A comparison failure at the final case still leaves a complete observation set.
        self.benchmarks.failure = (ALL_IDS[-1], {"verdict": "failed", "reason": "outside reference band",
                                                "raw": [0, 1000000000], "reference": "original comparison", "functional_checks": "passed"})
        original, report = self.invoke(FINAL, 1)
        self.assertEqual(report["pending"], [])
        self.assertEqual(report["cases"][-1]["status"], "failed")
        self.events.clear()
        _, unchanged = self.invoke([*FINAL, "--reuse-performance", str(original)], 1)
        self.assertEqual([case for action, case in self.events if action == "compare"], list(ALL_IDS))
        self.assertFalse(any(action == "timing begin" for action, _ in self.events))
        self.assertEqual(unchanged["cases"][-1]["result"], report["cases"][-1]["result"])

        self.write("benchmarks/component_performance_reference.json", "{}")
        self.invoke(ORDINARY, 0)
        self.events.clear()
        self.benchmarks.compare_result = "updated comparison"
        _, reviewed = self.invoke([*FINAL, "--reuse-performance", str(original)], 0)
        self.assertEqual([case for action, case in self.events if action == "compare"], list(ALL_IDS))
        self.assertEqual(reviewed["cases"][-1]["result"]["reference"], "updated comparison")
        self.assertTrue(original.exists())

    def test_owning_parser_changes_reopen_its_backend_and_shared_inputs_reopen_both(self):
        self.invoke(ORDINARY, 0)
        original, _ = self.invoke(FINAL, 0)
        self.write("tests/fps/peak.py", "changed acquisition protocol")
        for changed, expected in ((None, FPS_IDS), ("crates/machine_loop/src/lib.rs", ALL_IDS)):
            with self.subTest(changed=changed):
                if changed:
                    self.write(changed, "shared workload changed")
                self.invoke(ORDINARY, 0)
                self.events.clear()
                self.invoke([*FINAL, "--reuse-performance", str(original)], 0)
                self.assertEqual(tuple(case for action, case in self.events if action == "timing begin"), expected)

    def test_wrong_selection_interruption_and_missing_raw_never_complete_reuse(self):
        self.invoke(ORDINARY, 0)
        original, passed = self.invoke(FINAL, 0)
        variants = [
            ({**passed, "selection": []}, "exact performance selection"),
            ({**passed, "status": "interrupted"}, "acceptance report that finished"),
            ({**passed, "status": "invalid"}, "acceptance report that finished"),
            ({**passed, "pending": [FPS_IDS[-1]]}, "complete case inventory"),
            ({**passed, "cases": [{**passed["cases"][0], "origin": "reused"}, *passed["cases"][1:]]},
             "completed result"),
        ]
        passed["cases"][0]["result"].pop("raw")
        variants.append((passed, "did not pass"))
        for index, (report, reason) in enumerate(variants):
            with self.subTest(reason=reason):
                path = self.write(f".agent/tmp/altered-{index}.json", json.dumps(report))
                self.events.clear()
                _, rejected = self.invoke([*FINAL, "--reuse-performance", str(path)], 1)
                self.assertIn(reason, rejected["reason"])
                self.assertFalse(any(action == "timing begin" for action, _ in self.events))
        self.assertTrue(original.exists())

    def fps_reading(self, fps, *, verdict="failed"):
        return {
            "verdict": verdict, "reason": "Peak FPS outside the approved band" if verdict != "passed" else None,
            "peak": {"fps": fps}, "raw": [0, 1000000000],
            "comparison": {"minimum_fps": 95, "maximum_fps": 105},
            "reference": {"approved": True, "file_sha256": "f" * 64},
        }

    def mock_training(self, root, directory, group, candidate):
        self.events.append(("train", group["profile_sha256"]))
        self.assertEqual(root, self.root)
        self.assertEqual(candidate["revision"], git(root, "rev-parse", "HEAD").decode().strip())
        self.assertEqual(group["target"], PROFILE_SETTINGS["target"])
        profile = directory / "emulator.profdata"
        profile.parent.mkdir(parents=True, exist_ok=True)
        profile.write_bytes(b"fixture profile")
        # A synthetic trainer stands in for a compiler and the accepted recipe.
        # The coordinator still has to retain the selected candidate and digest.
        return {
            "active_sha256": ACTIVE_PROFILE, "target": PROFILE_SETTINGS["target"],
            "qualified_builds": [PROFILE_SETTINGS, RELEASE_SETTINGS], "candidate": candidate,
            "provisional": {"path": profile.relative_to(root).as_posix(),
                            "sha256": PROVISIONAL_PROFILE, "size": len(profile.read_bytes())},
            "training": {"recipe": "full-native-62", "case_count": 62, "status": "passed"},
        }

    def pgo_fixture(self):
        manifest = self.write("tools/native_profiles/manifest.json", "active fixture profile selection")
        payload = self.write(f"tools/native_profiles/{ACTIVE_PROFILE}.profdata.gz", "stored fixture profile")
        self.invoke(ORDINARY, 0)
        self.events.clear()
        return manifest, payload, manifest.read_bytes(), payload.read_bytes()

    def test_pgo_02_keeps_stored_profile_and_full_selection(self):
        manifest, payload, before_manifest, before_payload = self.pgo_fixture()
        self.benchmarks.failure = (FPS_IDS[0], self.fps_reading(95, verdict="passed"))
        with patch.object(performance_batch, "train_native_profile", self.mock_training):
            _, report = self.invoke(FINAL, 0)
        self.assertEqual(tuple(row["id"] for row in report["cases"]), ALL_IDS)
        self.assertTrue(all(row["status"] == "passed" for row in report["cases"]))
        for case, row in zip(FPS_IDS + COMPONENT_IDS, report["cases"]):
            if case in NATIVE_FPS_IDS + COMPONENT_IDS:
                self.assertEqual(row["result"]["inputs"]["artifact"]["pgo"]["profile_sha256"], ACTIVE_PROFILE)
        self.assertFalse(any(action in ("train", "provisional") for action, _ in self.events))
        self.assertEqual((manifest.read_bytes(), payload.read_bytes()), (before_manifest, before_payload))

    def test_pgo_02_keeps_existing_failures_for_fast_or_unverified_readings(self):
        manifest, payload, before_manifest, before_payload = self.pgo_fixture()
        component = COMPONENT_IDS[0]
        component_reference = {"id": "approved fixture", "sha256": "f" * 64, "reference_ns": "100",
                               "lower_percent": "-10", "upper_percent": "10"}
        observations = (
            (FPS_IDS[0], self.fps_reading(106)),
            (FPS_IDS[0], {**self.fps_reading(94), "verdict": "unverified",
                          "reason": "The reference is incompatible."}),
            (component, {"verdict": "failed", "reason": "time below the approved range",
                         "functional_checks": "passed", "reference": component_reference,
                         "peak": {"execution_ns": 89, "verified_units": 1}}),
            (component, {"verdict": "failed", "reason": "invalid component workload",
                         "functional_checks": "failed", "reference": component_reference,
                         "peak": {"execution_ns": 111, "verified_units": 1}}),
        )
        with patch.object(performance_batch, "train_native_profile") as train:
            for case_id, result in observations:
                with self.subTest(case_id=case_id, reason=result["reason"]):
                    self.benchmarks.failure = (case_id, result)
                    initial, report = self.invoke(FINAL, 1)
                    self.assertNotIn("pgo_refresh", report)
                    self.assertEqual(report["native_slowdowns"], [])
                    self.assertEqual(len(report["cases"]), 71)
                    self.assertEqual(report["cases"][-1]["status"], "passed")
                    _, rejected = self.invoke([*FINAL, "--recheck-pgo", str(initial)], 1)
                    self.assertIn("no valid native slowdowns", rejected["reason"])

            self.benchmarks.failure = None
            original_inputs = self.benchmarks.inputs
            invalid_artifacts = {FPS_IDS[0]: "invalid artifact", FPS_IDS[1]: {"pgo": "invalid profile"},
                                 "MX-FPS-03": {"native_support": "invalid support artifact"}}

            def inputs_with_malformed_provenance(case, profile=ACTIVE_PROFILE):
                inputs = original_inputs(case, profile)
                case_id = case if isinstance(case, str) else case.id
                if case_id in invalid_artifacts:
                    inputs["artifact"] = invalid_artifacts[case_id]
                return inputs

            with patch.object(self.benchmarks, "inputs", side_effect=inputs_with_malformed_provenance):
                _, report = self.invoke(FINAL, 1)
            self.assertEqual(report["pending"], [])
            self.assertEqual(report["native_slowdowns"], [])
            self.assertEqual([row["id"] for row in report["cases"] if row["status"] == "unverified"],
                             list(invalid_artifacts))
            self.assertEqual(report["cases"][-1]["status"], "passed")
            train.assert_not_called()
        self.assertEqual((manifest.read_bytes(), payload.read_bytes()), (before_manifest, before_payload))

    def test_pgo_03_trains_only_when_selected_and_rechecks_every_affected_case_for_acceptance(self):
        manifest, payload, before_manifest, before_payload = self.pgo_fixture()
        slow_case = FPS_IDS[0]
        self.benchmarks.failure = (slow_case, self.fps_reading(94))
        self.benchmarks.recheck_failure = (slow_case, self.fps_reading(96, verdict="passed"))

        def build(root, *, target, features, record_destination, provisional_profiles, target_dir):
            self.events.append(("release qualification", target))
            self.assertEqual(root, self.root)
            self.assertEqual(features, [])
            self.assertEqual(provisional_profiles[ACTIVE_PROFILE].sha256, PROVISIONAL_PROFILE)
            executable = target_dir / "amiga-studio"
            executable.parent.mkdir()
            executable.write_bytes(b"fixture application")
            record = {"settings": RELEASE_SETTINGS, "profile_sha256": PROVISIONAL_PROFILE,
                      "artifact_sha256": sha256(executable.read_bytes()).hexdigest()}
            record_destination.write_text(json.dumps(record), encoding="utf-8")
            return executable

        with (patch.object(performance_batch, "train_native_profile", self.mock_training),
              patch("tools.native_release.build_native", side_effect=build)):
            initial, failed = self.invoke(FINAL, 1)
            initial_bytes = initial.read_bytes()
            self.assertEqual(failed["pending"], [])
            self.assertEqual(failed["native_slowdowns"], [slow_case])
            self.assertIn(f"[INFO] Valid native slowdowns: {slow_case}", self.output)
            self.assertEqual([case for action, case in self.events if action == "timing begin"], list(ALL_IDS))
            self.assertFalse(any(action in ("train", "provisional") for action, _ in self.events))

            self.events.clear()
            _, rejected = self.invoke([*FINAL, "--verify-pgo", str(initial)], 1)
            self.assertIn("No completed native PGO training receipt", rejected["reason"])
            self.assert_no_benchmarks()

            diagnostic, focused = self.invoke([*FINAL, "--recheck-pgo", str(initial)], 0)
            self.assertIn(f"[INFO] Native PGO targeted recheck: {slow_case}", self.output)
            self.assertIn("[PASS] native PGO targeted recheck (diagnostic)", self.output)
            self.assertNotIn("[PASS] commit verification", self.output)
            self.assertEqual([case for action, case in self.events if action == "timing begin"], [slow_case])
            self.assertEqual([case for action, case in self.events if action == "train"], [ACTIVE_PROFILE])
            self.assertEqual(focused["mode"], "pgo-recheck")
            [before], [after] = focused["first_pass"]["cases"], focused["cases"]
            self.assertEqual((before["id"], after["id"]), (slow_case, slow_case))
            self.assertEqual(before["result"]["peak"]["fps"], 94)
            self.assertEqual(after["result"]["peak"]["fps"], 96)
            self.assertEqual(after["result"]["reference"], before["result"]["reference"])
            self.assertEqual(after["result"]["inputs"]["artifact"]["pgo"]["profile_sha256"], PROVISIONAL_PROFILE)
            self.assertNotIn("release_qualification", focused["pgo_refresh"])
            with self.assertRaisesRegex(ValueError, "accepted full commit run"):
                native_pgo_promote.passed_candidate(self.root, diagnostic)

            self.events.clear()
            accepted, report = self.invoke([*FINAL, "--verify-pgo", str(initial)], 0)
        self.assertEqual(initial.read_bytes(), initial_bytes)
        self.assertEqual([case for action, case in self.events if action == "timing begin"], list(PROFILE_DEPENDENT_IDS))
        unaffected = [case for case in ALL_IDS if case not in PROFILE_DEPENDENT_IDS]
        self.assertEqual([case for action, case in self.events if action == "compare"], unaffected)
        self.assertFalse(any(action == "train" for action, _ in self.events))
        self.assertEqual(tuple(row["id"] for row in report["cases"]), ALL_IDS)
        self.assertEqual(report["reuse"]["report"]["sha256"], sha256(initial_bytes).hexdigest())
        self.assertEqual(native_pgo_promote.passed_candidate(self.root, accepted)[0], report)
        first = {row["id"]: row for row in report["first_pass"]["cases"]}
        final = {row["id"]: row for row in report["cases"]}
        self.assertEqual(first[slow_case]["status"], "failed")
        self.assertEqual(final[slow_case]["status"], "passed")
        self.assertEqual(first["MX-FPS-02"]["status"], "passed")
        self.assertEqual(final["MX-FPS-02"]["origin"], "measured")
        self.assertEqual(final["MX-FPS-03"]["origin"], "measured")
        support = final["MX-FPS-03"]["result"]["inputs"]["artifact"]["native_support"]
        self.assertEqual(support["pgo"]["profile_sha256"], PROVISIONAL_PROFILE)
        self.assertTrue(all(final[case]["origin"] == "reused" for case in unaffected))
        self.assertEqual(report["pgo_refresh"]["status"], "passed")
        self.assertTrue(report["pgo_refresh"]["recovered"])
        self.assertEqual(report["pgo_refresh"]["release_qualification"], "passed")
        self.assertEqual(self.events[-1], ("release qualification", PROFILE_SETTINGS["target"]))
        release, = report["pgo_refresh"]["native_release_builds"]
        self.assertEqual(release["profile_sha256"], PROVISIONAL_PROFILE)
        self.assertEqual(release["settings"], RELEASE_SETTINGS)
        self.assertEqual(release["executable"]["sha256"], sha256(b"fixture application").hexdigest())
        self.assertEqual(report["pgo_refresh"]["profiles"][0]["provisional"]["sha256"], PROVISIONAL_PROFILE)
        self.assertEqual((manifest.read_bytes(), payload.read_bytes()), (before_manifest, before_payload))

    def test_pgo_03_trainer_merges_only_counters_from_all_verified_workloads(self):
        target = self.root / ".agent/tmp/training-fixture"
        compiler = self.write(".agent/tmp/llvm-profdata", "fixture merge tool")
        settings = {**PROFILE_SETTINGS, "linker": None, "rustflags": ["fixture-flag"]}
        specifications = (
            ("bench-package", "bench", "component", "bench"),
            ("fps-package", "example", "engine", "release"),
        )
        builds = [{**settings, "artifact": {
            "package": package, "kind": kind, "name": name, "cargo_profile": profile, "features": [],
        }} for package, kind, name, profile in specifications]
        self.write("tools/native_profiles/manifest.json", json.dumps({
            "schema": 1, "profiles": [{"sha256": ACTIVE_PROFILE, "qualified_builds": builds}],
        }))
        self.write("Cargo.lock", "locked fixture inputs")
        actions = []
        component_cases = set(COMPONENT_IDS)
        ordered_cases = (*NATIVE_FPS_IDS, *COMPONENT_IDS)

        def prepare(which):
            package, kind, name, profile = specifications[which]
            is_component = which == 0

            def create(directory, cases, *, calibration, run_directory, training):
                self.assertTrue(calibration)
                self.assertEqual(run_directory, target)
                _, _, artifact = training.build(package, kind, name, profile, (), ["cargo", name])
                inputs = {"artifact": artifact}
                case_ids = tuple(case if is_component else case.id for case in cases)
                self.assertEqual(case_ids, COMPONENT_IDS if is_component else NATIVE_FPS_IDS)

                def run_case(case):
                    case_id = case if is_component else case.id
                    actions.append(case_id)
                    operation = "--measure-peak" if is_component else "measure"
                    self.assertIn(case_id, component_cases if is_component else NATIVE_FPS_IDS)
                    for phase in ("--prepare-peak", operation):
                        raw = Path(training.environment(case_id, phase)["LLVM_PROFILE_FILE"])
                        raw.with_name("test.profraw").write_bytes(case_id.encode())
                    return {"case_id": case_id, "inputs": inputs, "verdict": "measured",
                            "peak": {"fixture": True}, "functional_checks": "passed"}

                return SimpleNamespace(evidence_inputs=lambda _: inputs, run_case=run_case)
            return create

        def process(command, *, cwd, env, stdout, stderr, **options):
            if command[0] == "cargo":
                name = command[1]
                artifact = next(item["artifact"] for item in builds if item["artifact"]["name"] == name)
                self.assertEqual(command[-2:], ["--target", PROFILE_SETTINGS["target"]])
                self.assertEqual(env["CARGO_TARGET_DIR"], str(target / "target"))
                flags = env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
                self.assertEqual(flags[:2], ["fixture-flag", "-C"])
                self.assertEqual(flags[2], f"profile-generate={target / 'default-raw'}")
                binary = Path(env["CARGO_TARGET_DIR"]) / name
                binary.parent.mkdir(exist_ok=True)
                binary.write_bytes(name.encode())
                message = {"target": {"name": name, "kind": [artifact["kind"]]}, "features": [],
                           "reason": "compiler-artifact", "executable": str(binary), "profile": {}}
                stdout.write((json.dumps(message) + "\n").encode())
                actions.append(f"build {name}")
            elif command[1] == "merge":
                self.assertEqual(command[2:4], ["--failure-mode=any", "--input-files"])
                raw = (cwd / command[4]).read_text(encoding="utf-8").splitlines()
                self.assertEqual(len(raw), 62)
                self.assertFalse(any("prepare-peak" in name for name in raw))
                self.assertEqual(tuple((cwd / name).read_bytes().decode() for name in raw), ordered_cases)
                (cwd / command[-1]).write_bytes(b"fixture merged profile")
                actions.append("merge")
            else:
                self.assertEqual(command[1:], ["show", "emulator.profdata"])
                actions.append("show")
            return SimpleNamespace(returncode=0)

        group = {**PROFILE_SETTINGS, "profile_sha256": ACTIVE_PROFILE}
        candidate = commit_handoff.snapshot(self.root)
        with (patch.dict(sys.modules, {"fps.peak": SimpleNamespace(prepare=prepare(1)),
                                       "component_performance_peak": SimpleNamespace(prepare=prepare(0))}),
              patch.object(native_pgo_training, "cargo_training_settings", return_value=(settings, compiler)),
              patch.object(native_pgo_training.subprocess, "run", side_effect=process),
              patch.object(native_pgo_training, "source_identity", return_value=candidate),
              contextlib.redirect_stdout(io.StringIO())):
            report = native_pgo_training.train(self.root, target, group, candidate)
        self.assertEqual(actions, ["build engine", "build component", *ordered_cases, "merge", "show"])
        self.assertEqual(report["training"]["case_count"], 62)
        self.assertEqual(report["candidate"], candidate)
        self.assertEqual(report["qualified_builds"], builds)
        self.assertEqual(report["provisional"]["sha256"], sha256(b"fixture merged profile").hexdigest())

    def test_pgo_04_failed_recheck_does_not_repeat_training_or_activate_profile(self):
        manifest, payload, before_manifest, before_payload = self.pgo_fixture()
        self.benchmarks.failure = (FPS_IDS[0], self.fps_reading(94))
        self.benchmarks.recheck_failure = (FPS_IDS[0], self.fps_reading(93))
        with patch.object(performance_batch, "train_native_profile", self.mock_training):
            initial, _ = self.invoke(FINAL, 1)
            initial_bytes = initial.read_bytes()
            diagnostic, report = self.invoke([*FINAL, "--recheck-pgo", str(initial)], 1)
            self.assertIn("[FAIL] native PGO targeted recheck (diagnostic)", self.output)
            _, recovered = self.invoke([*FINAL, "--recheck-pgo", str(initial)], 1)
        self.assertEqual([case for action, case in self.events if action == "train"], [ACTIVE_PROFILE])
        self.assertEqual(initial.read_bytes(), initial_bytes)
        self.assertEqual(report["pgo_refresh"]["status"], "failed")
        self.assertEqual(recovered["pgo_refresh"]["status"], "failed")
        self.assertTrue(recovered["pgo_refresh"]["recovered"])
        self.assertEqual(report["first_pass"]["cases"][0]["result"]["peak"]["fps"], 94)
        self.assertEqual(report["cases"][0]["result"]["peak"]["fps"], 93)
        with self.assertRaisesRegex(ValueError, "accepted full commit run"):
            native_pgo_promote.passed_candidate(self.root, diagnostic)
        self.assertEqual((manifest.read_bytes(), payload.read_bytes()), (before_manifest, before_payload))

    def test_source_changes_during_preparation_or_timing_invalidate_batch(self):
        self.invoke(ORDINARY, 0)
        self.benchmarks.during_preparation = lambda: self.write("unexpected-input.txt", "during preparation")
        _, report = self.invoke(FINAL, 1)
        self.assertIn("changed during benchmark preparation", report["reason"])
        self.assertTrue(all(row["status"] == "pending" for row in report["cases"]))
        (self.root / "unexpected-input.txt").unlink()
        self.benchmarks.during_preparation = None
        self.benchmarks.during_case = lambda: self.write("unexpected-input.txt", "during timing")
        _, report = self.invoke(FINAL, 1)
        self.assertEqual(report["status"], "invalid")
        self.assertTrue(all(row["status"] == "passed" for row in report["cases"]))


if __name__ == "__main__":
    unittest.main()

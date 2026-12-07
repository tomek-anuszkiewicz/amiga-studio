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
import performance_batch
import verify
from fps import peak, reference, runner
from fps.contracts.fixtures import mixed_engine, prepared_with, trace
from fps.selection import CASES as FPS_CASES
from tools.repository import git


FPS_IDS = tuple(case.id for case in FPS_CASES)
COMPONENT_IDS = tuple(component_performance.CASES)
ALL_IDS = FPS_IDS + COMPONENT_IDS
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

    def module(self, name):
        def prepare(directory, cases, *, calibration, run_directory):
            if directory.parent != run_directory:
                raise AssertionError("Preparation must share the selected aggregate run directory")
            self.events.append(("prepare begin", name))
            if self.preparation_error and name == "component":
                raise ValueError(self.preparation_error)
            if self.during_preparation and name == "component":
                self.during_preparation()
            self.events.append(("prepare end", name))
            return SimpleNamespace(
                evidence_inputs=self.inputs,
                run_case=lambda case: self.run(case, calibration),
                compare_case=self.compare,
            )
        return SimpleNamespace(prepare=prepare)

    def inputs(self, case):
        case_id = case if isinstance(case, str) else case.id
        return {"artifact_sha256": self.artifact.get(case_id, "a" * 64), "protocol": 1}

    def run(self, case, calibration):
        case_id = case if isinstance(case, str) else case.id
        self.events.append(("timing begin", case_id))
        if self.active:
            raise AssertionError(f"Overlapping timing: {self.active} and {case_id}")
        self.active.add(case_id)
        try:
            if self.during_case:
                self.during_case()
            if self.failure and case_id == self.failure[0]:
                if isinstance(self.failure[1], dict):
                    return {"case_id": case_id, "inputs": self.inputs(case), **self.failure[1]}
                raise self.failure[1]
            return {"case_id": case_id, "inputs": self.inputs(case),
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
        text = output.getvalue()
        for line in text.splitlines():
            if line.startswith("[INFO] Performance report: "):
                path = self.root / line.removeprefix("[INFO] Performance report: ")
                return path, json.loads(path.read_text(encoding="utf-8"))
        self.assertIn("[PENDING] Performance batch", text)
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

    def test_comparison_failure_can_be_retested_with_complete_raw_evidence(self):
        self.invoke(ORDINARY, 0)
        # A comparison failure at the final case still leaves a complete observation set.
        self.benchmarks.failure = (ALL_IDS[-1], {"verdict": "failed", "reason": "outside reference band",
                                                "raw": [0, 1000000000], "reference": "original comparison", "functional_checks": "passed"})
        original, report = self.invoke(FINAL, 1)
        self.assertEqual(report["pending"], [])
        self.assertEqual(report["cases"][-1]["status"], "failed")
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

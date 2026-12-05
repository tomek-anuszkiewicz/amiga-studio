"""Exercise the candidate gate without running timed benchmarks."""

import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import component_performance_gate as gate


CPU = "cpu/rle_roundtrip"
BLITTER = "BLT-01"
COPPER = "COP-01"


def reference_row(case_id):
    return {
        "workload": {"unit": "operation", "expected_units": 2, "fixture": {"digest": case_id}},
        "protocol": {"name": "fixed", "minimum_ms": 40 if case_id == CPU else 20, "sample_count": 3},
        "environment": {"cargo_profile": "bench"},
        "reference_ns": 100,
        "lower_percent": -5,
        "upper_percent": 5,
        "max_spread_percent": 15,
    }


def attempt(case_id, timings=(100, 100, 100)):
    row = reference_row(case_id)
    return {
        "status": "ok",
        "workload": row["workload"],
        "protocol": {**row["protocol"], "sample_count": len(timings)},
        "environment": row["environment"],
        "base_revision": "measured-revision",
        "working_changes": False,
        "build": {"executable_sha256": "test-executable", "profile": {"opt_level": "3"},
                  "elapsed_seconds": 0.4},
        "samples": [{"batches": 2, "units": 4, "elapsed_ns": value * 4} for value in timings],
        "elapsed_seconds": 0.3,
    }


class ComponentGateTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)
        self.run_number = 0

    def run_gate(self, *, selection, reference_cases, measurements=(), max_attempts=2, adaptive=()):
        self.run_number += 1
        reference = self.directory / f"reference-{self.run_number}.json"
        cases = {case_id: reference_row(case_id) for case_id in reference_cases}
        for case_id in adaptive:
            cases[case_id]["protocol"]["maximum_sample_count"] = 6
        original = (json.dumps({"schema_version": 1, "max_attempts": max_attempts, "cases": cases},
                               indent=2) + "\r\n").encode("utf-8")
        reference.write_bytes(original)
        results = self.directory / f"gate-{self.run_number}"
        options = ["--reference", str(reference), "--results-dir", str(results)]
        for case_id in selection:
            options.extend(("--case", case_id))

        reports = iter(measurements)

        def acquire(settings, directory):
            rows = next(reports)
            directory.mkdir()
            cases = {}
            for index, (case_id, row) in enumerate(rows.items()):
                raw_report = f"raw-{index}.json"
                (directory / raw_report).write_text(json.dumps(row), encoding="utf-8")
                cases[case_id] = [{**row, "raw_report": raw_report}]
            return {"schema_version": 1, "elapsed_seconds": 0.9,
                    "builds": {"benchmark": {"elapsed_seconds": 0.4}}, "cases": cases}

        with patch.object(gate, "measure_selection", side_effect=acquire) as measure, redirect_stdout(io.StringIO()):
            code = gate.main(options)
        self.assertEqual(reference.read_bytes(), original)
        return code, json.loads((results / "gate.json").read_bytes()), measure.call_args_list, results

    def test_complete_quick_list_and_only_recoverable_retries_keep_every_report(self):
        noisy = attempt(CPU, (80, 100, 120))
        normal = attempt(CPU)
        slow = attempt(BLITTER, (110, 110, 110))
        code, verdict, calls, results = self.run_gate(
            selection=(CPU, COPPER, BLITTER), reference_cases=(CPU, COPPER, BLITTER),
            measurements=({CPU: noisy, COPPER: attempt(COPPER), BLITTER: slow}, {CPU: normal, BLITTER: slow}),
        )
        self.assertEqual(code, 1)
        self.assertEqual(verdict["required_cases"], [CPU, COPPER, BLITTER])
        self.assertEqual([call.args for call in calls], [
            ({CPU: (40, 3), COPPER: (20, 3), BLITTER: (20, 3)}, results / "attempt-01"),
            ({CPU: (40, 3), BLITTER: (20, 3)}, results / "attempt-02"),
        ])
        self.assertEqual([verdict["cases"][case_id]["reason"] for case_id in (CPU, COPPER, BLITTER)],
                         ["within_band", "within_band", "confirmed_slowdown"])
        cpu = verdict["cases"][CPU]["attempts"]
        self.assertEqual([row["reason"] for row in cpu], ["sample_spread", "within_band"])
        self.assertEqual(verdict["cases"][BLITTER]["attempts"][1]["timing"]["delta_percent"], 10)
        self.assertGreaterEqual(verdict["elapsed_seconds"], sum(row["elapsed_seconds"] for row in verdict["rounds"]))
        for round_report, assessed, measured in zip(verdict["rounds"], cpu, (noisy, normal)):
            with self.subTest(round_report=round_report):
                saved = json.loads((results / round_report["attempt_report"]).read_bytes())
                self.assertEqual(saved["elapsed_seconds"], 0.9)
                self.assertEqual(round_report["builds"]["benchmark"]["elapsed_seconds"], 0.4)
                observation = assessed["input"]
                self.assertEqual(observation["elapsed_seconds"], 0.3)
                raw = results / observation["attempt_directory"] / observation["raw_report"]
                self.assertEqual(json.loads(raw.read_bytes()), measured)
                self.assertEqual(saved["cases"][CPU][0]["samples"], measured["samples"])

    def test_confirmed_speedup_fails_even_with_correct_guest_work(self):
        fast = attempt(CPU, (90, 90, 90))
        code, verdict, calls, _ = self.run_gate(selection=(CPU,), reference_cases=(CPU,),
                                                measurements=({CPU: fast}, {CPU: fast}))
        self.assertEqual((code, verdict["status"], len(calls)), (1, "failed", 2))
        case = verdict["cases"][CPU]
        self.assertEqual(case["reason"], "confirmed_speedup")
        self.assertEqual([row["timing"]["delta_percent"] for row in case["attempts"]], [-10, -10])

    def test_adaptive_stops_at_first_stable_window_and_preserves_every_acquisition(self):
        for timings in ((100, 100, 100), (150, 100, 100, 100), (150, 150, 100, 100, 100),
                        (100, 150, 150, 100, 100, 100)):
            with self.subTest(timings=timings):
                initial = {CPU: attempt(CPU, timings[:3]), COPPER: attempt(COPPER)}
                additions = [{CPU: attempt(CPU, (value,))} for value in timings[3:]]
                for addition in additions:
                    addition[CPU]["build"]["elapsed_seconds"] = 0.1
                code, verdict, calls, results = self.run_gate(
                    selection=(CPU, COPPER), reference_cases=(CPU, COPPER), adaptive=(CPU,),
                    measurements=[initial, *additions],
                )
                count = len(timings)
                self.assertEqual((code, verdict["status"], len(calls)), (0, "passed", count - 2))
                self.assertEqual([call.args[0] for call in calls], [
                    {CPU: (40, 3), COPPER: (20, 3)}, *[{CPU: (40, 1)} for _ in additions],
                ])
                [observed] = verdict["cases"][CPU]["attempts"]
                self.assertEqual(observed["sample_count"], count)
                self.assertEqual(observed["sample_numbers"], list(range(count - 2, count + 1)))
                self.assertEqual([row["reason"] for row in observed["windows"]],
                                 ["sample_spread"] * (count - 3) + ["within_band"])
                for snapshot, evidence, raw in zip(verdict["rounds"], observed["input"]["measurements"],
                                                   [initial, *additions], strict=True):
                    saved = json.loads((results / snapshot["attempt_report"]).read_bytes())
                    path = results / evidence["attempt_directory"] / evidence["raw_report"]
                    self.assertEqual(json.loads(path.read_bytes()), raw[CPU])
                    [normalized] = saved["cases"][CPU]
                    self.assertEqual(normalized["protocol"], raw[CPU]["protocol"])
                    self.assertEqual(normalized["samples"], raw[CPU]["samples"])

    def test_adaptive_persistent_disturbance_ends_at_six_samples(self):
        code, verdict, calls, _ = self.run_gate(
            selection=(CPU,), reference_cases=(CPU,), adaptive=(CPU,),
            measurements=({CPU: attempt(CPU, (80, 100, 120))},
                          *({CPU: attempt(CPU, (value,))} for value in (80, 100, 120))),
        )
        case = verdict["cases"][CPU]
        self.assertEqual((code, case["reason"], len(calls)), (1, "no_clean_attempt", 4))
        [observed] = case["attempts"]
        self.assertEqual(observed["sample_count"], 6)
        self.assertEqual([row["reason"] for row in observed["windows"]], ["sample_spread"] * 4)

    def test_adaptive_timing_deviation_requires_an_independent_attempt(self):
        first = {CPU: attempt(CPU, (80, 110, 110))}
        supplement = {CPU: attempt(CPU, (110,))}
        for second, reason in (((110, 110, 110), "confirmed_slowdown"),
                               ((100, 100, 100), "contradictory_attempts")):
            with self.subTest(second=second):
                code, verdict, calls, results = self.run_gate(
                    selection=(CPU,), reference_cases=(CPU,), adaptive=(CPU,),
                    measurements=(first, supplement, {CPU: attempt(CPU, second)}),
                )
                case = verdict["cases"][CPU]
                self.assertEqual((code, case["reason"]), (1, reason))
                self.assertEqual([call.args for call in calls], [
                    ({CPU: (40, 3)}, results / "attempt-01"),
                    ({CPU: (40, 1)}, results / "attempt-01-series-04"),
                    ({CPU: (40, 3)}, results / "attempt-02"),
                ])
                self.assertEqual([row["sample_count"] for row in case["attempts"]], [4, 3])

    def test_adaptive_missing_supplement_does_not_replace_or_hide_the_disturbed_window(self):
        initial = {CPU: attempt(CPU, (150, 100, 100))}
        code, verdict, calls, results = self.run_gate(
            selection=(CPU,), reference_cases=(CPU,), adaptive=(CPU,), measurements=(initial, {}),
        )
        case = verdict["cases"][CPU]
        self.assertEqual((code, case["reason"], len(calls)), (1, "runner_unverified", 2))
        [attempt_report] = case["attempts"]
        [first_window] = attempt_report["windows"]
        self.assertEqual((first_window["sample_numbers"], first_window["reason"]), ([1, 2, 3], "sample_spread"))
        recorded = json.loads((results / verdict["rounds"][1]["attempt_report"]).read_bytes())
        self.assertEqual(recorded["measurement"]["cases"], {})
        self.assertIn("one attempt for each selected case", recorded["error"])

    def test_correctness_and_comparability_failures_do_not_retry(self):
        incorrect = attempt(CPU, (80, 80, 80))
        incorrect["samples"][0]["units"] = 3
        for field in ("workload", "protocol", "environment", None):
            with self.subTest(field=field):
                candidate = attempt(CPU, (80, 80, 80))
                if field is None:
                    candidate = incorrect
                else:
                    candidate[field]["mismatch"] = True
                code, verdict, calls, _ = self.run_gate(selection=(CPU,), reference_cases=(CPU,),
                                                        measurements=({CPU: candidate},))
                self.assertEqual((code, len(calls)), (1, 1))
                case = verdict["cases"][CPU]
                observed = case["attempts"][0]
                if field is None:
                    self.assertEqual((case["status"], case["reason"]), ("failed", "incorrect_work"))
                    self.assertEqual(observed["sample_numbers"], [1])
                else:
                    self.assertEqual((case["status"], case["reason"]), ("unverified", "incompatible_attempt"))
                    self.assertEqual(observed["mismatched_fields"], [field])

    def test_missing_and_unexpected_reference_cases_block_selection_before_measurement(self):
        for rows, missing, extra in (
            ((), [CPU, COPPER], []), ((CPU,), [COPPER], []), ((CPU, COPPER, BLITTER), [], [BLITTER]),
        ):
            with self.subTest(rows=rows):
                code, verdict, calls, _ = self.run_gate(selection=(CPU, COPPER), reference_cases=rows)
                self.assertEqual((code, verdict["status"], calls), (1, "unverified", []))
                self.assertEqual(verdict["reason"], "reference_selection_mismatch")
                self.assertCountEqual(verdict["missing_reference_cases"], missing)
                self.assertEqual(verdict["unexpected_reference_cases"], extra)
                for case_id in missing:
                    self.assertEqual(verdict["cases"][case_id]["reason"], "missing_reference")

    def test_cli_measures_against_a_reference_with_recorded_build_settings(self):
        code, verdict, calls, results = self.run_gate(
            selection=(CPU,), reference_cases=(CPU,), measurements=({CPU: attempt(CPU)},),
        )
        self.assertEqual((code, verdict["status"], verdict["cases"][CPU]["reason"]), (0, "passed", "within_band"))
        self.assertEqual([call.args for call in calls], [({CPU: (40, 3)}, results / "attempt-01")])

    def test_disturbance_and_confirmation_stop_at_the_reference_limit(self):
        noisy = attempt(CPU, (80, 100, 120))
        fast = attempt(CPU, (90, 90, 90))
        unavailable = {"status": "unverified", "reason": "build failed"}
        for limit, attempts, reason in (
            (2, [noisy, noisy], "no_clean_attempt"), (1, [fast], "needs_confirmation"),
            (2, [fast, attempt(CPU)], "contradictory_attempts"), (2, [unavailable], "no_clean_attempt"),
        ):
            with self.subTest(limit=limit, reason=reason):
                code, verdict, calls, _ = self.run_gate(selection=(CPU,), reference_cases=(CPU,), max_attempts=limit,
                                                        measurements=({CPU: row} for row in attempts))
                case = verdict["cases"][CPU]
                self.assertEqual((code, case["status"], case["reason"]), (1, "unverified", reason))
                self.assertEqual(len(calls), len(attempts))
                self.assertEqual(len(case["attempts"]), len(attempts))

    def test_missing_measured_case_blocks_and_keeps_acquired_observations(self):
        code, verdict, calls, results = self.run_gate(selection=(CPU, COPPER), reference_cases=(CPU, COPPER),
                                                       measurements=({CPU: attempt(CPU)},))
        self.assertEqual((code, verdict["status"], len(calls)), (1, "unverified", 1))
        snapshot = json.loads((results / verdict["rounds"][0]["attempt_report"]).read_bytes())
        self.assertEqual(snapshot["measurement"]["cases"][CPU][0]["samples"], attempt(CPU)["samples"])
        self.assertIn("one attempt for each selected case", snapshot["error"])
        self.assertEqual(verdict["cases"][COPPER]["attempts"][0]["reason"], "runner_unverified")

    def test_output_collision_cannot_replace_the_reference(self):
        reference = self.directory / "reference.json"
        original = b'{"schema_version":1,"cases":{}}'
        reference.write_bytes(original)
        with redirect_stderr(io.StringIO()):
            code = gate.main(["--reference", str(reference), "--case", CPU, "--results-dir", str(reference)])
        self.assertEqual(code, 2)
        self.assertEqual(reference.read_bytes(), original)

    def test_existing_results_parent_keeps_reports_from_repeated_runs(self):
        reference = self.directory / "reference.json"
        reference.write_text(json.dumps({"schema_version": 1, "max_attempts": 2,
                                         "cases": {CPU: reference_row(CPU)}}), encoding="utf-8")
        parent = self.directory / "existing-results"
        parent.mkdir()
        options = ["--reference", str(reference), "--case", CPU, "--results-parent", str(parent)]
        measured = {"schema_version": 1, "cases": {CPU: [attempt(CPU)]}}

        with patch.object(gate, "measure_selection", return_value=measured) as measure, redirect_stdout(io.StringIO()):
            self.assertEqual(gate.main(options), 0)
            first, = parent.iterdir()
            first_report = (first / "gate.json").read_bytes()
            first_attempt = (first / "attempt-01/attempts.json").read_bytes()
            self.assertEqual(gate.main(options), 0)

        second, = set(parent.iterdir()) - {first}
        self.assertEqual([call.args for call in measure.call_args_list], [
            ({CPU: (40, 3)}, first / "attempt-01"),
            ({CPU: (40, 3)}, second / "attempt-01"),
        ])
        self.assertEqual((first / "gate.json").read_bytes(), first_report)
        self.assertEqual((first / "attempt-01/attempts.json").read_bytes(), first_attempt)
        self.assertEqual(json.loads((second / "gate.json").read_bytes())["status"], "passed")
        self.assertEqual(json.loads((second / "attempt-01/attempts.json").read_bytes()), measured)

    def test_cli_requires_selection_separate_from_reference(self):
        with redirect_stderr(io.StringIO()) as stderr, self.assertRaises(SystemExit) as error:
            gate.main(["--reference", str(self.directory / "reference.json")])
        self.assertEqual(error.exception.code, 2)
        self.assertIn("arguments are required: --case", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()

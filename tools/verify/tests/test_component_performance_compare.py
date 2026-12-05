"""Protect the standalone component timing verdict and its inputs."""

from copy import deepcopy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

VERIFY = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(VERIFY))
from component_performance_compare import compare


def reference_case():
    return {
        "workload": {"fixture_digest": "test-fixture", "unit": "instruction", "expected_units": 100},
        "protocol": {"sample_count": 3, "warmup_batches": 1},
        "environment": {"class": "fixture", "profile": "optimized"},
        "reference_ns": 100,
        "lower_percent": -5,
        "upper_percent": 5,
        "max_spread_percent": 4,
        "revision": "original-revision",
        "build": "original-build",
    }


def reference_document(*case_ids):
    return {"schema_version": 1, "max_attempts": 2, "cases": {key: reference_case() for key in case_ids}}


def attempt(*batch_times):
    expected = reference_case()
    return {
        "workload": expected["workload"],
        "protocol": expected["protocol"],
        "environment": expected["environment"],
        "status": "ok",
        "revision": "measured-revision",
        "build": "measured-build",
        "samples": [
            {"elapsed_ns": elapsed * batches, "units": 100 * batches, "batches": batches}
            for batches, elapsed in enumerate(batch_times, 1)
        ],
    }


def compare_cases(**cases):
    return compare(reference_document(*cases), {"schema_version": 1, "cases": cases})


def adaptive_attempt(*batch_times):
    measurements = [attempt(*batch_times[:3]), *(attempt(value) for value in batch_times[3:])]
    for measurement in measurements:
        measurement.update(base_revision="test-revision", working_changes=False,
                           build={"executable_sha256": "test-executable", "profile": {"opt_level": "3"}})
        measurement["protocol"]["sample_count"] = len(measurement["samples"])
    return {"measurements": measurements}


def compare_adaptive(*attempts):
    reference = reference_document("cpu")
    reference["cases"]["cpu"]["protocol"]["maximum_sample_count"] = 6
    return compare(reference, {"schema_version": 1, "cases": {"cpu": list(attempts)}})["cases"]["cpu"]


class ComponentPerformanceTests(unittest.TestCase):
    def test_gate_01_includes_boundaries_and_confirms_changes_on_both_sides(self):
        # Per-unit normalization must precede the median when sample batch counts vary.
        for elapsed, status, delta, reason in (
            (9500, "passed", -5, "within_band"),
            (10500, "passed", 5, "within_band"),
            (9499, "failed", -5.01, "confirmed_speedup"),
            (10501, "failed", 5.01, "confirmed_slowdown"),
        ):
            with self.subTest(elapsed=elapsed):
                measured = attempt(elapsed - 10, elapsed + 10, elapsed)
                series = [measured] if status == "passed" else [measured, deepcopy(measured)]
                verdict = compare_cases(cpu=series, copper=[attempt(10000, 10000, 10000)])
                case = verdict["cases"]["cpu"]
                self.assertEqual(verdict["status"], status)
                self.assertEqual(verdict["cases"]["copper"]["status"], "passed")
                self.assertEqual((case["status"], case["reason"]), (status, reason))
                metrics = case["attempts"][0]["timing"]
                self.assertEqual(metrics["median_ns_per_unit"], elapsed / 100)
                self.assertEqual(metrics["delta_percent"], delta)

    def test_gate_02_incorrect_guest_output_wins_over_the_faster_timing(self):
        first = attempt(9000, 9000, 9000)
        correct = compare_cases(blitter=[first, deepcopy(first)])["cases"]["blitter"]
        self.assertEqual((correct["status"], correct["reason"]), ("failed", "confirmed_speedup"))

        broken = deepcopy(first)
        broken.update(status="incorrect", reason="Last destination word was not written.")
        incorrect = compare_cases(blitter=[broken])["cases"]["blitter"]
        self.assertEqual((incorrect["status"], incorrect["reason"]), ("failed", "incorrect_work"))
        self.assertEqual(incorrect["attempts"][0]["input"], broken)
        self.assertNotIn("timing", incorrect["attempts"][0])

    def test_gate_02_runner_can_report_incorrect_work_before_timing_metadata_exists(self):
        broken = {"status": "incorrect", "reason": "CPU ended before executing the branch."}
        verdict = compare_cases(cpu=[broken])
        case = verdict["cases"]["cpu"]
        self.assertEqual((verdict["status"], case["reason"]), ("failed", "incorrect_work"))
        self.assertEqual(case["attempts"][0]["input"], broken)

    def test_gate_02_rejects_an_incomplete_batch_even_after_a_clean_attempt(self):
        clean = attempt(10000, 10000, 10000)
        incomplete = attempt(9300)
        incomplete["samples"][0]["units"] = 99
        verdict = compare_cases(cpu=[clean, incomplete])
        case = verdict["cases"]["cpu"]
        self.assertEqual((verdict["status"], case["reason"]), ("failed", "incorrect_work"))
        self.assertEqual(case["attempts"][1]["reason"], "unexpected_work_count")

    def test_gate_03_changed_fixture_protocol_or_environment_is_unverified(self):
        for group, field, changed in (
            ("workload", "fixture_digest", "different-fixture"),
            ("protocol", "warmup_batches", 2),
            ("environment", "class", "other-measuring-class"),
        ):
            with self.subTest(group=group):
                candidate = attempt(10000, 10000, 10000)
                candidate[group][field] = changed
                verdict = compare_cases(cpu=[candidate])
                case = verdict["cases"]["cpu"]
                self.assertEqual((verdict["status"], case["reason"]), ("unverified", "incompatible_attempt"))
                self.assertEqual(case["attempts"][0]["mismatched_fields"], [group])
                self.assertEqual(case["attempts"][0]["input"], candidate)

    def test_saved_attempts_and_references_ignore_only_the_retired_environment_label(self):
        for reference_label, attempt_label in (("saved-reference", None), (None, "saved-attempt"),
                                               ("saved-reference", "saved-attempt")):
            with self.subTest(reference_label=reference_label, attempt_label=attempt_label):
                reference = reference_document("cpu")
                expected = reference["cases"]["cpu"]["environment"]
                candidate = attempt(10000, 10000, 10000)
                observed = candidate["environment"]
                expected["local_build_overrides_present"] = False
                observed["local_build_overrides_present"] = False
                if reference_label:
                    expected["setup"] = reference_label
                if attempt_label:
                    observed["setup"] = attempt_label
                measurements = {"schema_version": 1, "cases": {"cpu": [candidate]}}
                original = deepcopy((reference, measurements))

                verdict = compare(reference, measurements)
                case = verdict["cases"]["cpu"]
                self.assertEqual((verdict["status"], case["reason"]), ("passed", "within_band"))
                self.assertEqual((reference, measurements), original)
                self.assertEqual(case["reference"], original[0]["cases"]["cpu"])
                self.assertEqual(case["attempts"][0]["input"], original[1]["cases"]["cpu"][0])

                observed["local_build_overrides_present"] = True
                verdict = compare(reference, measurements)
                case = verdict["cases"]["cpu"]
                self.assertEqual((verdict["status"], case["reason"]), ("unverified", "incompatible_attempt"))
                self.assertEqual(case["attempts"][0]["mismatched_fields"], ["environment"])

    def test_reference_with_only_the_retired_environment_label_is_invalid(self):
        reference = reference_document("cpu")
        reference["cases"]["cpu"]["environment"] = {"setup": "saved-reference"}
        candidate = attempt(10000, 10000, 10000)
        candidate["environment"] = {"setup": "saved-reference"}
        verdict = compare(reference, {"schema_version": 1, "cases": {"cpu": [candidate]}})
        self.assertEqual((verdict["status"], verdict["cases"]["cpu"]["reason"]),
                         ("unverified", "invalid_reference"))

    def test_gate_03_new_revision_and_build_are_comparable_but_required_row_must_exist(self):
        reference = reference_document("cpu", "copper")
        measured = attempt(10000, 10000, 10000)
        verdict = compare(reference, {"schema_version": 1, "cases": {"cpu": [measured]}})
        self.assertEqual(verdict["status"], "unverified")
        cpu = verdict["cases"]["cpu"]
        self.assertEqual(cpu["status"], "passed")
        self.assertEqual(cpu["reference"]["revision"], "original-revision")
        self.assertEqual(cpu["attempts"][0]["input"]["revision"], "measured-revision")
        self.assertEqual(verdict["cases"]["copper"]["reason"], "missing_attempt")

    def test_gate_03_missing_reference_does_not_allow_a_pass(self):
        measured = attempt(10000, 10000, 10000)
        verdict = compare(reference_document(), {"schema_version": 1, "cases": {"cpu": [measured]}})
        self.assertEqual(verdict["status"], "unverified")
        case = verdict["cases"]["cpu"]
        self.assertEqual(case["reason"], "missing_reference")
        self.assertEqual(case["attempts"][0]["input"], measured)

    def test_gate_03_build_failure_without_timing_fields_keeps_runner_reason(self):
        failed_build = {"status": "unverified", "reason": "The benchmark build did not finish."}
        verdict = compare_cases(cpu=[failed_build])
        case = verdict["cases"]["cpu"]
        self.assertEqual((verdict["status"], case["reason"]), ("unverified", "no_clean_attempt"))
        self.assertEqual(case["attempts"][0]["reason"], "runner_unverified")
        self.assertEqual(case["attempts"][0]["input"], failed_build)

    def test_gate_03_cli_preserves_reference_bytes_for_pass_failure_and_retry(self):
        stable = attempt(10000, 10000, 10000)
        slow = attempt(10900, 10900, 10900)
        noisy = attempt(9000, 10000, 11000)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            reference = root / "reference.json"
            original = (json.dumps(reference_document("cpu"), indent=2) + "\r\n").encode("utf-8")
            reference.write_bytes(original)
            attempts = root / "attempts.json"
            runs = (([stable], "passed"), ([slow, slow], "failed"), ([noisy, stable], "passed"))
            for index, (series, status) in enumerate(runs):
                with self.subTest(status=status, index=index):
                    attempts.write_text(json.dumps({"schema_version": 1, "cases": {"cpu": series}}),
                                        encoding="utf-8")
                    report = root / f"report-{index}.json"
                    result = self.run_cli(reference, attempts, "--report", str(report))
                    self.assertEqual(result.returncode, int(status != "passed"), result.stderr)
                    self.assertEqual(json.loads(report.read_bytes())["status"], status)
                    self.assertEqual(reference.read_bytes(), original)

            result = self.run_cli(reference, attempts, "--report", str(reference))
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(reference.read_bytes(), original)

    def test_cli_uses_exact_input_decimals_for_the_verdict(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            reference = root / "reference.json"
            original = json.dumps(reference_document("cpu")).replace('"upper_percent": 5',
                                                                      '"upper_percent": 4.9999999999999999')
            reference.write_text(original, encoding="utf-8")
            candidate = attempt(10500, 10500, 10500)
            attempts = root / "attempts.json"
            attempts.write_text(json.dumps({"schema_version": 1, "cases": {"cpu": [candidate, candidate]}}),
                                encoding="utf-8")
            result = self.run_cli(reference, attempts)
            self.assertEqual(result.returncode, 1, result.stderr)
            verdict = json.loads(result.stdout)
            self.assertEqual(verdict["cases"]["cpu"]["reason"], "confirmed_slowdown")
            self.assertEqual(verdict["cases"]["cpu"]["reference"]["upper_percent"], "4.9999999999999999")
            self.assertEqual(reference.read_text(encoding="utf-8"), original)

    def test_cli_malformed_attempts_report_unverified_and_leave_reference_intact(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            reference = root / "reference.json"
            original = json.dumps(reference_document("cpu")).encode("utf-8")
            reference.write_bytes(original)
            attempts = root / "attempts.json"
            attempts.write_text('{"schema_version": 1, "cases": {"cpu": []', encoding="utf-8")
            result = self.run_cli(reference, attempts)
            self.assertEqual(result.returncode, 1, result.stderr)
            verdict = json.loads(result.stdout)
            self.assertEqual((verdict["status"], verdict["reason"]), ("unverified", "invalid_input"))
            self.assertEqual(reference.read_bytes(), original)

    def test_gate_04_marks_disturbance_and_retains_all_attempts_in_order(self):
        stable = attempt(9800, 10000, 10200)
        noisy = attempt(9000, 10000, 11000)
        fast = attempt(9000, 9000, 9000)
        slow = attempt(11000, 11000, 11000)
        for series, status, reason, attempt_reasons in (
            ([stable], "passed", "within_band", ["within_band"]),
            ([noisy, stable], "passed", "within_band", ["sample_spread", "within_band"]),
            ([noisy, noisy], "unverified", "no_clean_attempt", ["sample_spread", "sample_spread"]),
            ([fast, slow], "unverified", "contradictory_attempts", ["below_band", "above_band"]),
            ([slow, stable], "unverified", "contradictory_attempts", ["above_band", "within_band"]),
            ([slow], "unverified", "needs_confirmation", ["above_band"]),
            ([noisy, fast], "unverified", "needs_confirmation", ["sample_spread", "below_band"]),
            ([noisy, noisy, stable], "unverified", "attempt_limit_exceeded",
             ["sample_spread", "sample_spread", "within_band"]),
        ):
            with self.subTest(status=status, reason=reason):
                verdict = compare_cases(cpu=series)
                case = verdict["cases"]["cpu"]
                self.assertEqual((verdict["status"], case["reason"]), (status, reason))
                self.assertEqual([row["input"] for row in case["attempts"]], series)
                self.assertEqual([row["reason"] for row in case["attempts"]], attempt_reasons)
        self.assertEqual(compare_cases(cpu=[noisy])["cases"]["cpu"]["attempts"][0]["timing"]["spread_percent"], 20)

    def test_adaptive_comparison_rejects_contradictory_clean_windows(self):
        candidate = adaptive_attempt(9400, 9400, 9600, 9700)
        case = compare_adaptive(candidate)
        self.assertEqual((case["status"], case["reason"]), ("unverified", "contradictory_windows"))
        [observed] = case["attempts"]
        self.assertEqual(observed["input"], candidate)
        self.assertEqual([(row["sample_numbers"], row["reason"]) for row in observed["windows"]],
                         [([1, 2, 3], "below_band"), ([2, 3, 4], "within_band")])

    def test_adaptive_never_mixes_incompatible_supplemental_samples(self):
        for field in ("workload", "environment", "protocol", "base_revision", "working_changes", "build"):
            with self.subTest(field=field):
                candidate = adaptive_attempt(15000, 10000, 10000, 10000)
                initial, supplemental = candidate["measurements"]
                if field in ("workload", "environment"):
                    supplemental[field]["mismatch"] = True
                elif field == "protocol":
                    supplemental[field]["sample_count"] = 3
                elif field == "build":
                    supplemental[field]["executable_sha256"] = "different-executable"
                elif field == "working_changes":
                    supplemental[field] = not initial[field]
                else:
                    supplemental[field] = "different-revision"
                case = compare_adaptive(candidate)
                self.assertEqual((case["status"], case["reason"]), ("unverified", "incompatible_attempt"))
                [observed] = case["attempts"]
                self.assertEqual(observed["sample_count"], 3)
                self.assertEqual([row["reason"] for row in observed["windows"]], ["sample_spread"])
                self.assertEqual(observed["input"]["measurements"], [initial, supplemental])

    def test_adaptive_supplement_requires_identifiable_initial_and_supplemental_builds(self):
        for index in (0, 1):
            with self.subTest(index=index):
                candidate = adaptive_attempt(15000, 10000, 10000, 10000)
                del candidate["measurements"][index]["build"]
                self.assertEqual(compare_adaptive(candidate)["reason"], "incompatible_attempt")

    def test_adaptive_confirmation_uses_the_same_candidate_revision_and_build(self):
        first = adaptive_attempt(11000, 11000, 11000)
        second = adaptive_attempt(11000, 11000, 11000)
        self.assertEqual(compare_adaptive(first, second)["reason"], "confirmed_slowdown")
        second["measurements"][0]["base_revision"] = "another-revision"
        case = compare_adaptive(first, second)
        self.assertEqual((case["status"], case["reason"]), ("unverified", "incompatible_attempt"))

    def test_adaptive_rejects_incorrect_supplemental_guest_work(self):
        candidate = adaptive_attempt(15000, 10000, 10000, 10000)
        candidate["measurements"][1]["samples"][0]["units"] -= 1
        case = compare_adaptive(candidate)
        self.assertEqual((case["status"], case["reason"]), ("failed", "incorrect_work"))
        self.assertEqual(case["attempts"][0]["measurements"][1]["sample_numbers"], [1])

    def test_adaptive_reference_and_evidence_enforce_the_series_and_attempt_limits(self):
        measured = adaptive_attempt(10000, 10000, 10000)
        for sample_count, maximum, max_attempts in ((4, 6, 2), (3, 5, 2), (3, 6, 3)):
            with self.subTest(sample_count=sample_count, maximum=maximum, max_attempts=max_attempts):
                reference = reference_document("cpu")
                reference["max_attempts"] = max_attempts
                reference["cases"]["cpu"]["protocol"].update(sample_count=sample_count, maximum_sample_count=maximum)
                report = compare(reference, {"schema_version": 1, "cases": {"cpu": [measured]}})
                self.assertEqual(report["cases"]["cpu"]["reason"], "invalid_reference")
        self.assertEqual(compare_adaptive(measured, measured, measured)["reason"], "attempt_limit_exceeded")
        self.assertEqual(compare_adaptive(adaptive_attempt(*([10000] * 7)))["reason"], "invalid_attempt_data")

    @staticmethod
    def run_cli(reference, attempts, *options):
        return subprocess.run(
            [sys.executable, str(VERIFY / "component_performance_compare.py"),
             "--reference", str(reference), "--attempts", str(attempts), *options],
            capture_output=True, text=True, encoding="utf-8",
        )


if __name__ == "__main__":
    unittest.main()

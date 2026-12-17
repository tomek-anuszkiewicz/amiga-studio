"""Check component benchmark reference validation and rate comparisons."""

from copy import deepcopy
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import component_performance_peak as peak
from component_performance_peak_compare import comparison, validate_compatibility, validate_reference
from component_peak_fixtures import CHIP, CPU, reference_document, reference_record
from verification_profile_fixtures import benchmark_inputs


class ReferenceContractTests(unittest.TestCase):
    def test_time_per_unit_uses_inclusive_endpoints_on_both_sides(self):
        for case, percent, lower, upper in ((CPU, 10, 900, 1100), (CHIP, 5, 950, 1050)):
            row = {**reference_record(), "lower_percent": -percent, "upper_percent": percent}
            for elapsed, verdict in ((lower - 1, "failed"), (lower, "passed"),
                                     (upper, "passed"), (upper + 1, "failed")):
                with self.subTest(case=case, elapsed=elapsed):
                    self.assertEqual(comparison(case, row, {"execution_ns": elapsed, "verified_units": 10})[0], verdict)
        with self.assertRaisesRegex(ValueError, "±10%"):
            comparison(CPU, {**reference_record(), "upper_percent": 11},
                       {"execution_ns": 1000, "verified_units": 10})

    def test_reference_validates_approval_numbers_protocol_selection_and_units(self):
        valid = reference_document()
        validate_reference(valid, [CPU], peak.CASES, peak.PROTOCOL)
        variants = [
            ({"status": "proposed"}, "approval"),
            ({"protocol": {**peak.PROTOCOL, "observation_ns": 3_000_000_000}}, "protocol"),
            ({"cases": {}}, "missing"),
            ({"cases": {CPU: reference_record(), "unknown": reference_record()}}, "selection"),
            ({"cases": {CPU: {**reference_record(), "reference_ns": "NaN"}}}, "finite"),
        ]
        for changes, error in variants:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                validate_reference({**valid, **changes}, [CPU], peak.CASES, peak.PROTOCOL)
        build = benchmark_inputs(CPU)
        row = reference_record(environment=build["environment"])
        inputs = {**deepcopy(row), **deepcopy(build), "protocol": peak.PROTOCOL}
        for field in ("fixture", "unit"):
            modified = deepcopy(inputs)
            modified["workload"][field] = "incorrect"
            with self.assertRaisesRegex(ValueError, "fixture, work count or unit"):
                validate_compatibility(CPU, row, modified, peak.PROTOCOL)
        for setting, value, reason in (
            ("local_build_overrides_present", True, "build settings differ"),
            ("cargo_profile", "dev", "build settings differ"),
            ("profile", {"opt_level": "0"}, "build settings differ"),
            ("launch_mode", "browser", "build settings or launch mode"),
        ):
            modified = deepcopy(inputs)
            modified["environment"][setting] = value
            with self.assertRaisesRegex(ValueError, reason):
                validate_compatibility(CPU, row, modified, peak.PROTOCOL)
        modified = deepcopy(inputs)
        modified["artifact"]["profile"]["opt_level"] = "0"
        modified["environment"]["profile"]["opt_level"] = "0"
        with self.assertRaisesRegex(ValueError, "optimized Cargo bench profile"):
            validate_compatibility(CPU, row, modified, peak.PROTOCOL)

    def test_only_top_level_fixture_source_fingerprint_is_ignored(self):
        workload = {"case_id": CHIP, "unit": "word", "expected_per_batch": {"units": 10, "reads": 2},
                    "fixture": {"id": "example", "source_sha256": "older", "image_sha256": "image"}}
        build = benchmark_inputs(CHIP)
        record = reference_record(workload, build["environment"])
        inputs = {**deepcopy(record), **deepcopy(build), "protocol": dict(peak.PROTOCOL)}
        inputs["workload"]["fixture"]["source_sha256"] = "current"
        validate_compatibility(CHIP, record, inputs, peak.PROTOCOL)
        self.assertEqual(inputs["workload"]["fixture"]["source_sha256"], "current")
        self.assertEqual(workload["fixture"]["source_sha256"], "older")
        for field, altered in (
            ("fixture", {**workload["fixture"], "id": "other"}),
            ("fixture", {**workload["fixture"], "image_sha256": "other"}),
            ("unit", "byte"),
            ("expected_per_batch", {"units": 10, "reads": 1}),
            ("expected_per_batch", {"units": 11, "reads": 2}),
        ):
            with self.subTest(field=field, altered=altered), self.assertRaisesRegex(ValueError, "different fixture"):
                validate_compatibility(CHIP, record, {**inputs, "workload": {**workload, field: altered}},
                                       peak.PROTOCOL)
        with self.assertRaisesRegex(ValueError, "measurement protocol"):
            validate_compatibility(CHIP, record, {**inputs, "protocol": {}}, peak.PROTOCOL)

if __name__ == "__main__":
    unittest.main()

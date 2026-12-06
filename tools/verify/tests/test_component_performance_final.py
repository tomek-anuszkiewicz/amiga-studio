"""Protect final component traces, preparation and exact reference admission."""

from copy import deepcopy
from fractions import Fraction
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import component_performance_final as final
from component_performance_final_compare import comparison, validate_compatibility, validate_reference


CPU = "cpu/rle_roundtrip"
CHIP = "BLT-01"


def trace(rows, *, warmup=250):
    # Encode the Rust file format independently of the parser's Struct objects.
    encoded = bytearray(b"AMIGACP1")
    encoded.extend((warmup * 1_000_000).to_bytes(8, "little"))
    for boundary, duration, units in rows:
        for value in (boundary * 1_000_000, duration * 1_000_000, units):
            encoded.extend(value.to_bytes(8, "little"))
    return bytes(encoded)


def observations(units=10):
    return [(100, 60, units), (200, 50, units), (270, 45, units),
            (375, 20, units), (500, 30, units)] + [
                (boundary, 90, units) for boundary in range(600, 2501, 100)
            ]


def reference_record(workload=None, environment=None):
    return {
        "workload": workload or {"unit": "block round trip"},
        "environment": environment or {"local_build_overrides_present": False, "launch_mode": "native"},
        "reference_ns": "100",
        "lower_percent": -10,
        "upper_percent": 10,
        "evidence": ["calibration fixture"],
    }


def reference_document(record=None):
    return {
        "schema_version": 1, "id": "test reference", "status": "approved",
        "protocol": dict(final.PROTOCOL),
        "cases": {CPU: record or reference_record()},
    }


class PeakContractTests(unittest.TestCase):
    def test_peak_uses_first_eligible_window_per_start_and_excludes_setup_from_rate(self):
        report = final.calculate_peak(trace(observations()), 10)
        self.assertEqual(report["elapsed_wall_ns"], 2_500_000_000)
        self.assertEqual(report["verified_batches"], 25)
        self.assertEqual(report["verified_units"], 250)
        peak = report["peak"]
        self.assertEqual((peak["start_wall_ns"], peak["end_wall_ns"]), (200_000_000, 500_000_000))
        self.assertEqual((peak["execution_ns"], peak["verified_units"]), (95_000_000, 30))
        self.assertEqual(peak["ns_per_unit"], float(Fraction(95_000_000, 30)))
        self.assertAlmostEqual(peak["units_per_second"], 30 / 0.095)

    def test_exact_endpoint_is_eligible_and_overshoot_only_contributes_validity(self):
        slow = [(boundary, 100, 10) for boundary in range(100, 2201, 100)]
        almost = slow + [(2300, 4, 10), (2400, 4, 10)]
        exact = final.calculate_peak(trace(almost + [(2500, 1, 10)]), 10)
        self.assertEqual(exact["peak"]["execution_ns"], 9_000_000)
        self.assertEqual(exact["peak"]["end_wall_ns"], 2_500_000_000)
        overshoot = final.calculate_peak(trace(almost + [(2501, 1, 10)]), 10)
        self.assertEqual(overshoot["peak"]["execution_ns"], 108_000_000)
        self.assertEqual(overshoot["peak"]["end_wall_ns"], 2_400_000_000)
        self.assertEqual(overshoot["elapsed_wall_ns"], 2_501_000_000)
        self.assertEqual(overshoot["verified_batches"], 25)
        self.assertEqual(overshoot["execution_ns"], 2_209_000_000)
        with self.assertRaisesRegex(ValueError, "verified work differs"):
            final.calculate_peak(trace(almost + [(2501, 1, 9)]), 10)

    def test_rejects_zero_time_short_warmup_partial_and_invalid_tail(self):
        rows = observations()
        variants = [
            (trace(rows[:-1]), "Incomplete component observation"),
            (trace(rows, warmup=249), "incomplete warmup"),
            (trace(rows)[:-1], "partial batch record"),
            (trace(rows[:-1] + [(2500, 0, 10)]), "execution duration"),
            (trace(rows[:-1] + [(2500, 101, 10)]), "execution duration"),
            (trace(rows[:-1] + [(2500, 90, 9)]), "verified work differs"),
            (trace(rows + [(2501, 1, 10)]), "wall-time boundary"),
            (trace([(245, 60, 10), (2501, 60, 10)]), "No complete component"),
        ]
        for data, error in variants:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                final.calculate_peak(data, 10)


class ReferenceContractTests(unittest.TestCase):
    def test_cpu_uses_inclusive_time_per_unit_endpoints_on_both_sides(self):
        for elapsed, verdict in [(899, "failed"), (900, "passed"), (1100, "passed"), (1101, "failed")]:
            with self.subTest(elapsed=elapsed):
                self.assertEqual(comparison(CPU, reference_record(), {
                    "execution_ns": elapsed, "verified_units": 10,
                })[0], verdict)
        with self.assertRaisesRegex(ValueError, "±10%"):
            comparison(CPU, {**reference_record(), "upper_percent": 11},
                       {"execution_ns": 1000, "verified_units": 10})

    def test_reference_validates_approval_numbers_protocol_selection_and_units(self):
        valid = reference_document()
        validate_reference(valid, [CPU], final.CASES, final.PROTOCOL)
        variants = [
            ({"status": "proposed"}, "approval"),
            ({"protocol": {**final.PROTOCOL, "observation_ns": 3_000_000_000}}, "protocol"),
            ({"cases": {}}, "missing"),
            ({"cases": {CPU: reference_record(), "unknown": reference_record()}}, "selection"),
            ({"cases": {CPU: {**reference_record(), "reference_ns": "NaN"}}}, "finite"),
        ]
        for changes, error in variants:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                validate_reference({**valid, **changes}, [CPU], final.CASES, final.PROTOCOL)
        inputs = deepcopy(reference_record())
        for field in ("fixture", "unit"):
            modified = deepcopy(inputs)
            modified["workload"][field] = "incorrect"
            with self.assertRaisesRegex(ValueError, "fixture, work count or unit"):
                validate_compatibility(CPU, reference_record(), modified)
        for setting, value in (("local_build_overrides_present", True), ("launch_mode", "browser")):
            modified = deepcopy(inputs)
            modified["environment"][setting] = value
            with self.assertRaisesRegex(ValueError, "build settings or launch mode"):
                validate_compatibility(CPU, reference_record(), modified)

    def test_duplicate_reference_case_is_rejected_when_read(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "reference.json"
            path.write_text('{"cases":{"cpu/rle_roundtrip":{},"cpu/rle_roundtrip":{}}}', encoding="utf-8")
            with patch.object(final, "REFERENCE", path), self.assertRaisesRegex(ValueError, "duplicate fields"):
                final.prepare(Path(temporary) / "pending", [CPU])
            self.assertFalse((Path(temporary) / "pending").exists())


class AcquisitionContractTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.binary = self.root / "benchmark"
        self.binary.write_bytes(b"fixture executable")
        self.image = b"fixture guest image"
        self.source = {"revision": "bench revision", "worktree_sha256": "worktree digest", "dirty": True}
        self.events = []
        self.failure = None
        self.duration_ms = 25
        self.reference = self.root / "reference.json"
        self.mock("REFERENCE", self.reference)
        self.mock("source_identity", return_value=self.source)
        self.mock("checked_output", return_value="tool version")
        self.mock("build_overrides_present", return_value=False)
        self.mock("build_target", side_effect=self.build)
        self.mock("fixture_digest", return_value="fixture digest")
        self.mock("run_binary", side_effect=self.benchmark)

    def mock(self, name, *args, **kwargs):
        patcher = patch.object(final, name, *args, **kwargs)
        self.addCleanup(patcher.stop)
        return patcher.start()

    def build(self, package, target):
        self.events.append(("build", package, target))
        return self.binary, {"opt_level": "3"}

    def benchmark(self, binary, operation, case_id, directory):
        self.assertEqual(binary, self.binary)
        self.events.append((operation, case_id))
        workload = {
            "case_id": case_id, "expected_per_batch": {"units": 10},
            "fixture": {"id": "fixed example"}, "unit": "verified operation",
        }
        if case_id == CPU:
            workload["fixture"]["image_sha256"] = hashlib.sha256(self.image).hexdigest()
        if operation == "--prepare-final":
            if case_id == CPU:
                (directory / "program.bin").write_bytes(self.image)
            final.write_json(directory / "workload.json", workload)
        else:
            if self.failure:
                return self.failure
            final.write_json(directory / "measured-workload.json", workload)
            (directory / "batches.bin").write_bytes(trace([
                (boundary, self.duration_ms, 10) for boundary in range(100, 2501, 100)
            ]))
        return subprocess.CompletedProcess(operation, 0, "", "")

    def test_calibration_prepares_all_then_measures_and_retains_reproducible_evidence(self):
        prepared = final.prepare(self.root / "calibration", (CPU, CHIP), calibration=True)
        self.assertEqual(self.events, [
            ("build", "test_runner", "bench_instructions"),
            ("build", "agnus", "bench_agnus"),
            ("--prepare-final", CPU),
            ("--prepare-final", CHIP),
        ])
        evidence = prepared.run_case(CPU)
        self.assertEqual(evidence["verdict"], "measured")
        self.assertEqual(evidence["functional_checks"], "passed")
        self.assertEqual(evidence["source"], self.source)
        self.assertEqual(evidence["peak"]["ns_per_unit"], 2_500_000)
        self.assertTrue(Path(evidence["manifest"]).is_file())
        self.assertTrue(Path(evidence["trace"]).is_file())
        self.assertEqual(evidence, json.loads((Path(evidence["trace"]).parent / "result.json").read_bytes()))
        self.assertEqual(self.events[-1], ("--measure-final", CPU))
        with self.assertRaisesRegex(ValueError, "already has an attempt"):
            prepared.run_case(CPU)

    def test_failed_preflight_and_incorrect_work_cannot_pass_even_with_good_trace(self):
        with self.assertRaisesRegex(ValueError, "reference is unavailable"):
            final.prepare(self.root / "pending", [CPU])
        self.assertEqual(self.events, [])
        with patch.object(final, "build_target", side_effect=ValueError("build failed")):
            with self.assertRaisesRegex(ValueError, "build failed"):
                final.prepare(self.root / "failed build", [CPU, CHIP], calibration=True)
        self.assertFalse(self.events)
        prepared = final.prepare(self.root / "calibration", [CPU], calibration=True)
        inputs = prepared.evidence_inputs(CPU)
        reference = reference_document(reference_record(inputs["workload"], inputs["environment"]))
        reference["cases"][CPU]["reference_ns"] = 2_500_000
        final.write_json(self.reference, reference)
        accepted = final.prepare(self.root / "acceptance", [CPU])
        self.failure = subprocess.CompletedProcess([], 3, "", "wrong guest output after the best window")
        (self.root / "acceptance" / "cpu-rle_roundtrip" / "batches.bin").write_bytes(trace(observations()))
        evidence = accepted.run_case(CPU)
        self.assertEqual(evidence["verdict"], "incorrect")
        self.assertIn("wrong guest output", evidence["reason"])
        self.assertNotIn("peak", evidence)

    def test_comparison_recomputes_peak_and_rejects_missing_or_modified_raw_evidence(self):
        calibration = final.prepare(self.root / "calibration", [CPU], calibration=True)
        prior = calibration.run_case(CPU)
        inputs = calibration.evidence_inputs(CPU)
        reference = reference_document(reference_record(inputs["workload"], inputs["environment"]))
        reference["cases"][CPU]["reference_ns"] = 2_500_000
        final.write_json(self.reference, reference)
        original = self.reference.read_bytes()
        accept = final.prepare(self.root / "acceptance", [CPU])
        attempt_count = self.events.count(("--measure-final", CPU))
        row = accept.compare_case(CPU, {**prior, "peak": {"ns_per_unit": 333}})
        self.assertEqual(row["peak"], prior["peak"])
        self.assertEqual(row["verdict"], "passed")
        self.assertEqual(row["reference"]["id"], reference["id"])
        self.assertEqual(self.events.count(("--measure-final", CPU)), attempt_count)
        self.assertEqual(self.reference.read_bytes(), original)
        Path(prior["trace"]).write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "retained trace changed"):
            accept.compare_case(CPU, prior)

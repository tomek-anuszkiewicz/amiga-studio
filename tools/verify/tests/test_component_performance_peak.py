"""Protect component peak traces, preparation and exact reference admission."""

from copy import deepcopy
from contextlib import redirect_stdout
from fractions import Fraction
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import component_performance_peak as peak
import performance_batch
from performance_evidence import publish_report
from component_peak_fixtures import CHIP, CPU, reference_document, reference_record
from verification_profile_fixtures import build_receipt, expected_build_settings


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


def write_report(path, report):
    publish_report(report, path)


class PeakContractTests(unittest.TestCase):
    def test_peak_uses_first_eligible_window_per_start_and_excludes_setup_from_rate(self):
        report = peak.calculate_peak(trace(observations()), 10)
        self.assertEqual(report["elapsed_wall_ns"], 2_500_000_000)
        self.assertEqual(report["verified_batches"], 25)
        self.assertEqual(report["verified_units"], 250)
        window = report["peak"]
        self.assertEqual((window["start_wall_ns"], window["end_wall_ns"]), (200_000_000, 500_000_000))
        self.assertEqual((window["execution_ns"], window["verified_units"]), (95_000_000, 30))
        self.assertEqual(window["ns_per_unit"], float(Fraction(95_000_000, 30)))
        self.assertAlmostEqual(window["units_per_second"], 30 / 0.095)

    def test_exact_endpoint_is_eligible_and_overshoot_only_contributes_validity(self):
        slow = [(boundary, 100, 10) for boundary in range(100, 2201, 100)]
        almost = slow + [(2300, 4, 10), (2400, 4, 10)]
        exact = peak.calculate_peak(trace(almost + [(2500, 1, 10)]), 10)
        self.assertEqual(exact["peak"]["execution_ns"], 9_000_000)
        self.assertEqual(exact["peak"]["end_wall_ns"], 2_500_000_000)
        overshoot = peak.calculate_peak(trace(almost + [(2501, 1, 10)]), 10)
        self.assertEqual(overshoot["peak"]["execution_ns"], 108_000_000)
        self.assertEqual(overshoot["peak"]["end_wall_ns"], 2_400_000_000)
        self.assertEqual(overshoot["elapsed_wall_ns"], 2_501_000_000)
        self.assertEqual(overshoot["verified_batches"], 25)
        self.assertEqual(overshoot["execution_ns"], 2_209_000_000)
        with self.assertRaisesRegex(ValueError, "verified work differs"):
            peak.calculate_peak(trace(almost + [(2501, 1, 9)]), 10)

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
                peak.calculate_peak(data, 10)


class ReferenceContractTests(unittest.TestCase):
    def test_duplicate_reference_case_is_rejected_when_read(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "reference.json"
            path.write_text('{"cases":{"cpu/rle_roundtrip":{},"cpu/rle_roundtrip":{}}}', encoding="utf-8")
            with patch.object(peak, "REFERENCE", path):
                reference = peak.Reference.load()
            self.assertIsNone(reference.document)
            self.assertIn("duplicate fields", reference.error)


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
        self.prepare_failure = {}
        self.measure_failure = {}
        self.workload_updates = {}
        self.interrupt_case = None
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
        patcher = patch.object(peak, name, *args, **kwargs)
        self.addCleanup(patcher.stop)
        return patcher.start()

    def compiler_settings(self, package, target):
        return {"target": "x86_64-pc-windows-msvc", "compiler": {"release": "fixture", "commit-hash": "f" * 40},
                "linker": {"kind": "fixture linker", "version": "1"},
                "artifact": {"package": package, "kind": "bench", "name": target,
                             "cargo_profile": "bench", "features": []}}

    def expected_environment(self, case):
        package, target = ("cpu_tests", "bench_instructions") if case == CPU else ("agnus", "bench_agnus")
        cargo_config = peak.REPO_ROOT / ".cargo/config.toml"
        return {**expected_build_settings(self.compiler_settings(package, target)), "profile": {"opt_level": "3"},
                "cargo_profile": "bench", "rustc": "tool version", "cargo": "tool version",
                "cargo_config_sha256": hashlib.sha256(cargo_config.read_bytes()).hexdigest(),
                "local_build_overrides_present": False, "launch_mode": "native benchmark process"}

    def build(self, package, target, *, training=None):
        self.assertIsNone(training)
        self.events.append(("build", package, target))
        digest = hashlib.sha256(self.binary.read_bytes()).hexdigest()
        return self.binary, {"opt_level": "3"}, build_receipt(
            self.compiler_settings(package, target), sha256=digest, cargo_lock_sha256="b" * 64,
        )

    def benchmark(self, binary, operation, case_id, directory, *, env=None):
        self.assertEqual(binary, self.binary)
        self.events.append((operation, case_id))
        workload = {
            "case_id": case_id, "expected_per_batch": {"units": 10},
            "fixture": {"id": "fixed example"}, "unit": "verified operation",
        }
        if case_id == CPU:
            workload["fixture"]["image_sha256"] = hashlib.sha256(self.image).hexdigest()
        workload.update(self.workload_updates.get((operation, case_id), {}))
        if operation == "--prepare-peak":
            if case_id in self.prepare_failure:
                return self.prepare_failure[case_id]
            if case_id == CPU:
                (directory / "program.bin").write_bytes(self.image)
            write_report(directory / "workload.json", workload)
        else:
            if case_id == self.interrupt_case:
                raise KeyboardInterrupt
            if case_id in self.measure_failure:
                return self.measure_failure[case_id]
            write_report(directory / "measured-workload.json", workload)
            (directory / "batches.bin").write_bytes(trace([
                (boundary, self.duration_ms, 10) for boundary in range(100, 2501, 100)
            ]))
        return subprocess.CompletedProcess(operation, 0, "", "")

    def test_calibration_prepares_all_then_measures_and_retains_reproducible_evidence(self):
        prepared = peak.prepare(self.root / "calibration", (CPU, CHIP), calibration=True)
        self.assertEqual(self.events, [
            ("build", "cpu_tests", "bench_instructions"),
            ("build", "agnus", "bench_agnus"),
            ("--prepare-peak", CPU),
            ("--prepare-peak", CHIP),
        ])
        evidence = prepared.run_case(CPU)
        self.assertEqual(evidence["verdict"], "measured")
        self.assertEqual(evidence["functional_checks"], "passed")
        self.assertEqual(evidence["source"], self.source)
        self.assertEqual(evidence["peak"]["ns_per_unit"], 2_500_000)
        self.assertIsNone(evidence["inputs"]["artifact"]["pgo"]["profile_sha256"])
        self.assertEqual(evidence["inputs"]["artifact"]["sha256"], hashlib.sha256(b"fixture executable").hexdigest())
        self.assertEqual(evidence["inputs"]["environment"], self.expected_environment(CPU))
        self.assertTrue(Path(evidence["manifest"]).is_file())
        self.assertTrue(Path(evidence["trace"]).is_file())
        self.assertEqual(evidence, json.loads((Path(evidence["trace"]).parent / "result.json").read_bytes()))
        self.assertEqual(self.events[-1], ("--measure-peak", CPU))
        with self.assertRaisesRegex(ValueError, "already has an attempt"):
            prepared.run_case(CPU)

    def reference_from(self, prepared, cases, *, ns=2_500_000):
        reference = reference_document()
        reference["cases"] = {}
        for case in cases:
            inputs = prepared.evidence_inputs(case)
            reference["cases"][case] = reference_record(deepcopy(inputs["workload"]), self.expected_environment(case))
            limit = 10 if case == CPU else 5
            reference["cases"][case].update(reference_ns=ns, lower_percent=-limit, upper_percent=limit)
        return reference

    def test_unavailable_target_leaves_the_later_target_available(self):
        def build(package, target, **kwargs):
            if package == "cpu_tests":
                self.events.append(("build", package, target))
                raise ValueError("first target unavailable")
            return self.build(package, target, **kwargs)

        with patch.object(peak, "build_target", side_effect=build):
            prepared = peak.prepare(self.root / "target-failed", [CPU, CHIP], calibration=True)
        unavailable = prepared.run_case(CPU)
        self.assertEqual(unavailable["verdict"], "unverified")
        self.assertIn("first target unavailable", unavailable["reason"])
        self.assertIsNone(unavailable["inputs"])
        self.assertEqual(prepared.run_case(CHIP)["verdict"], "measured")
        self.assertEqual(self.events, [
            ("build", "cpu_tests", "bench_instructions"), ("build", "agnus", "bench_agnus"),
            ("--prepare-peak", CHIP), ("--measure-peak", CHIP),
        ])

    def test_missing_case_setup_and_incorrect_preparation_do_not_block_later_case(self):
        second = "BLT-02"
        self.prepare_failure = {
            CPU: subprocess.CompletedProcess([], 1, "", "assembler missing"),
            CHIP: subprocess.CompletedProcess([], 3, "", "wrong fixture output"),
        }
        prepared = peak.prepare(self.root / "case-failed", [CPU, CHIP, second], calibration=True)
        unavailable, failed, later = [prepared.run_case(case) for case in (CPU, CHIP, second)]
        self.assertEqual((unavailable["verdict"], unavailable["reason"]), ("unverified", "assembler missing"))
        self.assertEqual((failed["verdict"], failed["reason"]), ("failed", "wrong fixture output"))
        self.assertEqual(later["verdict"], "measured")
        self.assertEqual(self.events[-1], ("--measure-peak", second))

    def test_valid_capture_survives_missing_or_incompatible_reference_for_one_case(self):
        captured = peak.prepare(self.root / "missing", [CPU, CHIP])
        unavailable = captured.run_case(CHIP)
        self.assertEqual((unavailable["verdict"], unavailable["functional_checks"]), ("unverified", "passed"))
        self.assertIn("reference is unavailable", unavailable["reason"])
        reference = self.reference_from(captured, [CPU, CHIP])
        reference["cases"][CPU]["workload"]["unit"] = "different unit"
        reference["cases"][CHIP]["workload"]["fixture"]["source_sha256"] = "prior fingerprint"
        write_report(self.reference, reference)
        accepted = peak.prepare(self.root / "incompatible", [CPU, CHIP])
        unavailable = accepted.run_case(CPU)
        self.assertEqual((unavailable["verdict"], unavailable["functional_checks"]), ("unverified", "passed"))
        self.assertIn("different fixture, work count or unit", unavailable["reason"])
        passing = accepted.run_case(CHIP)
        self.assertEqual(passing["verdict"], "passed")
        self.assertEqual(passing["inputs"]["workload"]["fixture"]["source_sha256"], "fixture digest")
        self.assertEqual(self.events[-2:], [("--measure-peak", CPU), ("--measure-peak", CHIP)])

    def test_incorrect_work_and_out_of_band_rate_keep_separate_failure_evidence(self):
        calibration = peak.prepare(self.root / "calibration", [CPU, CHIP], calibration=True)
        write_report(self.reference, self.reference_from(calibration, [CPU, CHIP], ns=1_000_000))
        accepted = peak.prepare(self.root / "acceptance", [CPU, CHIP])
        self.measure_failure[CPU] = subprocess.CompletedProcess([], 3, "", "wrong guest output after the best window")
        (self.root / "acceptance" / "cpu-rle_roundtrip" / "batches.bin").write_bytes(trace(observations()))
        failed = accepted.run_case(CPU)
        self.assertEqual(failed["verdict"], "failed")
        self.assertIn("wrong guest output", failed["reason"])
        self.assertNotIn("peak", failed)
        too_slow = accepted.run_case(CHIP)
        self.assertEqual((too_slow["verdict"], too_slow["reason"], too_slow["functional_checks"]),
                         ("failed", "time above the approved range", "passed"))
        self.assertEqual(too_slow["peak"]["ns_per_unit"], 2_500_000)

    def test_workload_change_is_failed_even_with_valid_rate(self):
        prepared = peak.prepare(self.root / "wrong-work", [CHIP], calibration=True)
        self.workload_updates["--measure-peak", CHIP] = {"expected_per_batch": {"units": 11}}
        evidence = prepared.run_case(CHIP)
        self.assertEqual(evidence["verdict"], "failed")
        self.assertEqual(evidence["reason"], "Measured workload differs from the prepared case.")
        self.assertNotIn("peak", evidence)

    def test_interruption_propagates_and_keeps_case_record(self):
        prepared = peak.prepare(self.root / "interruption", [CPU, CHIP], calibration=True)
        previous = prepared.run_case(CPU)
        self.interrupt_case = CHIP
        with self.assertRaises(KeyboardInterrupt):
            prepared.run_case(CHIP)
        self.assertEqual(peak.read_json(self.root / "interruption" / CHIP / "result.json")["verdict"], "interrupted")
        self.assertEqual(peak.read_json(Path(previous["trace"]).parent / "result.json"), previous)

    def test_comparison_recomputes_peak_and_rejects_missing_or_modified_raw_evidence(self):
        calibration = peak.prepare(self.root / "calibration", [CPU], calibration=True)
        prior = calibration.run_case(CPU)
        inputs = calibration.evidence_inputs(CPU)
        reference = reference_document(reference_record(inputs["workload"], self.expected_environment(CPU)))
        reference["cases"][CPU]["reference_ns"] = 2_500_000
        write_report(self.reference, reference)
        original = self.reference.read_bytes()
        accept = peak.prepare(self.root / "acceptance", [CPU])
        attempt_count = self.events.count(("--measure-peak", CPU))
        row = accept.compare_case(CPU, {**prior, "peak": {"ns_per_unit": 333}})
        self.assertEqual(row["peak"], prior["peak"])
        self.assertEqual(row["verdict"], "passed")
        self.assertEqual(row["reference"]["id"], reference["id"])
        self.assertEqual(self.events.count(("--measure-peak", CPU)), attempt_count)
        self.assertEqual(self.reference.read_bytes(), original)
        Path(prior["trace"]).write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "retained trace changed"):
            accept.compare_case(CPU, prior)

    def test_changed_binary_uses_same_approval_and_requires_fresh_observations(self):
        calibration = peak.prepare(self.root / "calibration", [CPU, CHIP], calibration=True)
        prior = calibration.run_case(CPU)
        reference = self.reference_from(calibration, [CPU, CHIP])
        reference["cases"][CHIP]["upper_percent"] = 6
        write_report(self.reference, reference)
        replacement = b"replacement fixture executable"
        self.binary.write_bytes(replacement)
        checked = peak.prepare(self.root / "checked", [CPU, CHIP])
        attempts = self.events.count(("--measure-peak", CPU))
        with self.assertRaisesRegex(ValueError, "no compatible verified observations"):
            checked.compare_case(CPU, prior)
        self.assertEqual(self.events.count(("--measure-peak", CPU)), attempts)
        cpu = checked.run_case(CPU)
        self.assertEqual(cpu["verdict"], "passed")
        self.assertEqual(self.events.count(("--measure-peak", CPU)), attempts + 1)
        self.assertEqual(cpu["inputs"]["artifact"]["sha256"], hashlib.sha256(replacement).hexdigest())
        self.assertNotEqual(cpu["inputs"]["artifact"]["sha256"], prior["inputs"]["artifact"]["sha256"])
        self.assertEqual(cpu["inputs"]["environment"], prior["inputs"]["environment"])
        self.assertEqual(cpu["reference"]["sha256"], peak.sha256(self.reference))
        chip = checked.run_case(CHIP)
        self.assertEqual(chip["verdict"], "unverified")
        self.assertIn("approved inclusive ±5% band", chip["reason"])

    def test_compare_run_recomputes_each_component_and_keeps_failures_in_scope(self):
        run = self.root / "aggregate"
        prepared = peak.prepare(run / "component", [CPU, CHIP], calibration=True, run_directory=run)
        measured = [prepared.run_case(case) for case in (CPU, CHIP)]
        entries = [{"id": case, "backend": "component"} for case in (CPU, CHIP)]
        report = {"status": "measured", "selection": entries, "cases": [
            {**entry, "status": "measured", "origin": "measured", "result": {**row, "peak": {}}}
            for entry, row in zip(entries, measured)
        ]}
        aggregate = run / "performance.json"
        write_report(aggregate, report)
        original_report = aggregate.read_bytes()
        write_report(self.reference, self.reference_from(prepared, [CPU, CHIP]))
        original_events = self.events.copy()
        comparison_report = peak.compare_run(run)
        self.assertEqual(comparison_report["status"], "passed")
        self.assertEqual([row["peak"] for row in comparison_report["cases"]], [row["peak"] for row in measured])
        self.assertEqual(aggregate.read_bytes(), original_report)
        self.assertEqual(self.events, original_events)
        Path(measured[0]["trace"]).write_bytes(b"corrupt trace")
        comparison_report = peak.compare_run(run)
        self.assertEqual(comparison_report["status"], "failed")
        self.assertEqual([row["verdict"] for row in comparison_report["cases"]], ["unverified", "passed"])
        self.assertIn("retained trace changed", comparison_report["cases"][0]["reason"])

    def test_compare_run_follows_reuse_to_capture_and_rejects_an_invalidated_run(self):
        origin = peak.prepare(self.root / "origin", [CHIP], calibration=True)
        captured = origin.run_case(CHIP)
        write_report(self.reference, self.reference_from(origin, [CHIP]))
        run = self.root / "reused"
        prepared = peak.prepare(run / "component", [CHIP], run_directory=run)
        accepted = prepared.compare_case(CHIP, captured)
        entry = {"id": CHIP, "backend": "component"}
        aggregate = run / "performance.json"
        report = {"status": "passed", "selection": [entry], "cases": [
            {**entry, "status": "passed", "origin": "reused", "result": accepted}
        ]}
        write_report(aggregate, report)
        comparison_report = peak.compare_run(run)
        self.assertEqual(comparison_report["status"], "passed")
        self.assertEqual(comparison_report["cases"], [accepted])
        self.assertFalse((prepared.directory / CHIP / "batches.bin").exists())
        write_report(aggregate, {**report, "status": "invalid"})
        with self.assertRaisesRegex(ValueError, "run was invalidated"):
            peak.compare_run(prepared.directory)

    def test_comparison_detects_a_changed_prepared_manifest(self):
        captured = peak.prepare(self.root / "capture", [CHIP], calibration=True)
        measured = captured.run_case(CHIP)
        manifest = Path(measured["manifest"])
        write_report(self.reference, self.reference_from(captured, [CHIP]))
        self.assertEqual(peak.compare_run(captured.directory)["status"], "passed")
        content = peak.read_json(manifest)
        content["calibration"] = False
        write_report(manifest, content)
        comparison_report = peak.compare_run(captured.directory)
        self.assertEqual(comparison_report["status"], "failed")
        self.assertIn("preparation manifest changed", comparison_report["cases"][0]["reason"])

    def test_batch_remeasures_only_when_retained_component_files_are_missing(self):
        cases = tuple(performance_batch.SelectedCase(case, "component", "native", "fixture", case)
                      for case in (CPU, CHIP))
        capture = peak.prepare(self.root / "calibration", (CPU, CHIP), calibration=True)
        write_report(self.reference, self.reference_from(capture, (CPU, CHIP)))
        candidate = {"revision": "fixture revision", "paths": {}}
        with (patch.object(performance_batch, "snapshot", return_value=candidate),
              redirect_stdout(io.StringIO())):
            code, original, report = performance_batch.run(self.root, self.root, cases)
            self.assertEqual(code, 0)
            evidence = report["cases"][0]["result"]
            original_bytes = original.read_bytes()
            trace = Path(evidence["trace"])
            manifest = Path(evidence["manifest"])
            for path, affected in ((manifest, (CPU, CHIP)), (trace.with_name("result.json"), (CPU,)),
                                   (trace, (CPU,))):
                with self.subTest(missing=path.name):
                    saved = path.read_bytes()
                    path.unlink()
                    self.events.clear()
                    try:
                        code, _, retry = performance_batch.run(self.root, self.root, cases, reuse=original)
                    finally:
                        path.write_bytes(saved)
                    self.assertEqual(code, 0)
                    self.assertEqual([event for event in self.events if event[0] == "--measure-peak"],
                                     [("--measure-peak", case) for case in affected])
                    first, second = retry["cases"]
                    self.assertEqual((first["origin"], first["status"]), ("measured", "passed"))
                    self.assertIn(path.name, first["reuse_failure"]["reason"])
                    self.assertNotEqual(first["result"]["trace"], evidence["trace"])
                    self.assertEqual(second["origin"], "measured" if CHIP in affected else "reused")
                    self.assertEqual(second["status"], "passed")
                    self.assertEqual(original.read_bytes(), original_bytes)

            trace.write_bytes(b"changed trace")
            self.events.clear()
            code, _, rejected = performance_batch.run(self.root, self.root, cases, reuse=original)
            self.assertEqual(code, 1)
            self.assertFalse(any(event[0] == "--measure-peak" for event in self.events))
            self.assertEqual(rejected["cases"][0]["origin"], "reused")
            self.assertIn("retained trace changed", rejected["cases"][0]["reason"])

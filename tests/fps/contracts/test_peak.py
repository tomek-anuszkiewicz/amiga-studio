"""Check peak FPS windows, workload evidence and protected comparisons."""

from copy import deepcopy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import contracts
from fps import execution, field_trace, observations, peak as runner_peak, reference, selection
from contracts.fixtures import FPS_CASES, SOURCE, case, mixed_engine, mixed_game, prepared_with, trace

NS = field_trace.SECOND_NS


def floppy_game_write(pristine):
    points = trace()
    return {
        "workload": "write", "fullscreen": True, "scene_field": 24, "write_flushed": True,
        "renderer": "Glow WebGL", "display": {"pixels_per_point": 1.0, "screen_scale": "Fit"},
        "field_boundaries_ns": points,
        "reopened_adf": {
            "source": "indexeddb", "revision": 3,
            "adf": observations.disk_observations(pristine[:10752] + bytes(
                (index & 255) ^ 0xA5 for index in range(512)
            ) + pristine[11264:]),
        },
        "sample": {
            "seconds": 24.0, "midpoint_seconds": 12.0, "fields": 2400, "fps": 100.0,
            **{name: {"field": points[offset][0], "ready": True,
                      "guest": {"marker": 0x4652, "transfers": count, "fault": 0}}
               for name, offset, count in (("start", 0, 3), ("midpoint", 1200, 30), ("end", 2400, 57))},
        },
    }


class PeakFpsTests(unittest.TestCase):
    def test_inventory_contains_all_cases_once_in_the_published_order(self):
        actual = [(row.suite, row.id, row.platform, row.group, row.workload) for row in selection.CASES]
        expected = list(FPS_CASES)
        self.assertEqual(actual, expected)
        self.assertEqual(len(set(actual)), 18)

    def test_first_complete_window_and_overshoot(self):
        before = [0, 450, 630, 810, 990, 1170, 1350, 1470, 1800]
        times = before + list(range(2800, 24000, 1000)) + [24001]
        points = [[index, milliseconds * 1_000_000] for index, milliseconds in enumerate(times)]
        peak = field_trace.peak(points)
        self.assertEqual((peak["start_field"], peak["end_field"]), (1, 7))
        self.assertEqual((peak["start_ns"], peak["end_ns"]), (450_000_000, 1_470_000_000))
        self.assertEqual(peak["fields"], 6)
        self.assertAlmostEqual(peak["fps"], 6 / 1.02, places=14)
        self.assertEqual(peak["observed_ns"], 24_001_000_000)

    def test_inclusive_end_and_excluded_partial_tail(self):
        seconds = [0, 4, 8, 12, 16, 20, 23, 23.2, 23.4, 23.6, 23.8, 24]
        points = [[index, round(value * NS)] for index, value in enumerate(seconds)]
        self.assertEqual(field_trace.peak(points)["end_ns"], 24 * NS)
        self.assertEqual(field_trace.peak(points)["fields"], 5)
        points[-1][1] += 1
        self.assertLess(field_trace.peak(points)["end_ns"], 24 * NS)
        with self.assertRaisesRegex(ValueError, "ended before"):
            field_trace.peak(points[:-1])
        with self.assertRaisesRegex(ValueError, "no full"):
            field_trace.peak([[0, 0], [1, NS // 2], [2, 25 * NS]])
        bad = deepcopy(points)
        del bad[1]
        with self.assertRaisesRegex(ValueError, "skips a completed field"):
            field_trace.peak(bad)

    def test_mixed_engine_comparison_uses_equal_work_rather_than_terminal_field_count(self):
        native, browser = mixed_engine(), mixed_engine(rate=110)
        self.assertEqual(observations.validate(runner_peak.MIXED_NATIVE, native)[0]["observed_fields"], 2400)
        self.assertEqual(observations.validate(runner_peak.MIXED_BROWSER, browser)[0]["observed_fields"], 2640)
        observations.verify_matching_work(native, browser)
        for key in ("emulated_ccks", "width", "height", "pc", "guest"):
            with self.subTest(key=key):
                bad = deepcopy(browser)
                bad["checkpoint"][key] = "mismatch"
                with self.assertRaisesRegex(ValueError, key):
                    observations.verify_matching_work(native, bad)

    def test_game_rejects_focus_input_and_the_peak_cap(self):
        browser = case("MX-FPS-04")
        raw = mixed_game(120)
        self.assertEqual(observations.validate(browser, raw)[0]["fps"], 120.0)
        for reason in ("Browser Game lost focus", "Browser Game received input"):
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                observations.validate(browser, {**raw, "error": reason})
        with self.assertRaisesRegex(ValueError, "190"):
            observations.validate(browser, mixed_game(190))
        native = case("MX-FPS-02")
        raw.update(sample=None, boot_mode=execution.NATIVE_LIBRARY_BOOT_MODE,
                   interruption={"event": "pointer_moved", "stage": "warmup"})
        with self.assertRaisesRegex(InterruptedError, "pointer_moved during warmup"):
            observations.validate(native, raw)

    def test_browser_game_write_requires_publication_and_correct_disk_in_both_halves(self):
        item = case("FL-FPS-08")
        pristine = bytes(880 * 1024)
        raw = floppy_game_write(pristine)
        self.assertEqual(observations.validate(item, raw, pristine)[0]["fps"], 100.0)
        invalid = (
            (("sample", "midpoint", "guest", "transfers"), 3, "did not advance in both halves"),
            (("sample", "end", "guest", "transfers"), 30, "did not advance in both halves"),
            (("sample", "midpoint", "guest", "fault"), 1, "recorded a fault"),
            (("sample", "midpoint", "field"), 1281, "do not match"),
            (("write_flushed",), False, "publication"),
            (("reopened_adf", "revision"), 0, "committed IndexedDB ADF revision"),
            (("reopened_adf", "adf", "scratch_sha256"), "bad", "512 expected scratch bytes"),
            (("reopened_adf", "adf", "prefix_sha256"), "bad", "outside the floppy scratch sector"),
        )
        for path, value, reason in invalid:
            with self.subTest(path=path):
                bad = deepcopy(raw)
                location = bad
                for key in path[:-1]:
                    location = location[key]
                location[path[-1]] = value
                with self.assertRaisesRegex(ValueError, reason):
                    observations.validate(item, bad, pristine)

    def test_native_game_write_checks_the_managed_library_disk(self):
        item = case("FL-FPS-06")
        pristine = bytes(880 * 1024)
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            disposable = directory / "input.adf"
            disposable.write_bytes(pristine)
            relative = Path("library/game/disks/managed.adf")
            saved = directory / "game" / relative
            saved.parent.mkdir(parents=True)
            saved.write_bytes(pristine[:10752] + observations.floppy.WRITE_PATTERN + pristine[11264:])
            raw = floppy_game_write(pristine)
            raw.pop("reopened_adf")
            raw.update(boot_mode=execution.NATIVE_LIBRARY_BOOT_MODE, managed_disk=relative.as_posix())
            prepared = prepared_with([item], directory)
            inputs = {"workload": {"adf_sha256": execution.sha256(disposable)}}
            prepared.setups[item] = runner_peak.CaseSetup(directory / "executable", disposable, disposable, inputs)
            result = {}
            with (patch.object(prepared, "verify_inputs"),
                  patch.object(prepared, "native_measurement", return_value=raw)):
                prepared.observe(item, result)
            self.assertEqual(disposable.read_bytes(), pristine)
            self.assertEqual(result["raw"]["external_adf"], observations.disk_observations(saved.read_bytes()))
            self.assertEqual(observations.validate(item, raw, pristine)[0]["fps"], 100.0)
            with self.assertRaisesRegex(ValueError, "confirm a Library launch"):
                observations.validate(item, {**raw, "boot_mode": "manual-setup-df0"}, pristine)

    def test_approval_scope_unit_and_band_endpoints(self):
        inputs = {"protocol": dict(field_trace.PROTOCOL), "launch_mode": "native-uncapped",
                  "artifact": {"sha256": "candidate"}}
        record = {"approved": True, "approval": "fixture decision", "unit": "fields/s",
                     "tolerance": 0.05, "fps": 100.0, "runtime": {},
                     "inputs": reference.compatibility(inputs)}
        for measured, verdict in ((95, "passed"), (105, "passed"), (94.999, "failed"), (105.001, "failed")):
            result = {"inputs": inputs, "runtime": {}, "peak": {"fps": measured}}
            reference.compare("case", result, record, "fixture digest")
            self.assertEqual(result["verdict"], verdict)
            self.assertEqual(result["comparison"]["minimum_fps"], 95)
            self.assertEqual(result["comparison"]["maximum_fps"], 105)
        for change in ({"approved": False}, {"approval": ""}, {"unit": "seconds"}, {"tolerance": 0.10},
                       {"inputs": {**inputs, "launch_mode": "browser"}}, {"inputs": {"workload": "other"}},
                       {"inputs": {"build": {"local_overrides": True}}},
                       {"inputs": {"protocol": {**field_trace.PROTOCOL, "horizon_ns": 10 * NS}}}):
            with self.subTest(change=change):
                result = {"inputs": inputs, "runtime": {}, "peak": {"fps": 100}}
                reference.compare("case", result, {**record, **change}, "fixture digest")
                self.assertEqual(result["verdict"], "unverified")
                self.assertIn("peak FPS", result["reason"])
                self.assertNotIn("comparison", result)
                self.assertEqual("reference" in result, "inputs" in change)
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "reference.json"
            original = json.dumps({"schema": 1, "cases": {"one": record}}).encode()
            path.write_bytes(original)
            self.assertEqual(reference.load(path)[0], {"one": record})
            self.assertEqual(path.read_bytes(), original)
            path.write_text('{"schema": 1, "cases": {"one": {}, "one": {}}}', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Duplicate"):
                reference.load(path)

    def test_missing_reference_keeps_a_measured_peak_unverified(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            artifact = root / "candidate"
            artifact.write_bytes(b"fixture executable")
            raw = mixed_engine()
            item = runner_peak.MIXED_NATIVE
            with (patch.dict(runner_peak.REFERENCE_PATHS, {selection.MIXED_LOAD_FPS: root / "missing.json"}),
                  patch.object(runner_peak, "source_identity", return_value=SOURCE),
                  patch.object(execution, "build_settings", return_value={"profile": "release"}),
                  patch.object(runner_peak.mixed_native_engine, "build_example", return_value=artifact),
                  patch.object(runner_peak.mixed_native_engine, "measure", return_value=raw) as measure):
                prepared = runner_peak.prepare(root / "output", [item])
                result = prepared.run_case(item)
            measure.assert_called_once_with(artifact)
            self.assertEqual(result["verdict"], "unverified")
            self.assertIn("reference file is missing", result["reason"])
            self.assertEqual(result["raw"], raw)
            self.assertEqual(result["peak"]["fps"], 100)
            self.assertIsNone(result["reference"])

    def test_local_build_settings_keep_valid_measurement_unverified(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        item = runner_peak.MIXED_NATIVE
        prepared = prepared_with([item], root, references={})
        prepared.setups[item].inputs["build"] = {"profile": "release", "local_overrides": True}
        prepared.references[item.id] = {
            "approved": True, "approval": "fixture approval", "fps": 100, "unit": "fields/s",
            "tolerance": 0.05, "inputs": reference.compatibility(prepared.evidence_inputs(item)), "runtime": {},
        }
        with (patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", return_value=mixed_engine()) as measure):
            result = prepared.run_case(item)
        measure.assert_called_once()
        self.assertEqual(result["peak"]["fps"], 100)
        self.assertEqual(result["verdict"], "unverified")
        self.assertEqual(result["reason"], execution.LOCAL_OVERRIDES_REASON)

    def test_reuse_checks_both_engine_traces_without_timing(self):
        with tempfile.TemporaryDirectory() as temporary:
            runner = prepared_with((runner_peak.MIXED_NATIVE, runner_peak.MIXED_BROWSER), Path(temporary))
            native, browser = mixed_engine(), mixed_engine(110)
            browser["browser_version"] = "fixture-browser"
            with (patch.object(runner, "verify_inputs"),
                  patch.object(runner, "native_measurement", return_value=native) as native_timer,
                  patch.object(runner, "browser_measurement", return_value=browser) as browser_timer):
                native_result = runner.run_case(runner_peak.MIXED_NATIVE)
                browser_result = runner.run_case(runner_peak.MIXED_BROWSER)
                self.assertEqual(native_result["verdict"], "measured")
                self.assertEqual(browser_result["verdict"], "measured")
                self.assertEqual(browser_result["native_support"]["source"], SOURCE)
                self.assertEqual(browser_result["native_support"]["raw"], native)
                self.assertEqual(runner.compare_case(runner_peak.MIXED_NATIVE, native_result)["verdict"], "measured")
                self.assertEqual(runner.compare_case(runner_peak.MIXED_BROWSER, browser_result)["verdict"], "measured")
                mismatched = deepcopy(browser_result)
                mismatched["native_support"]["raw"]["checkpoint"]["pc"] += 2
                bad = runner.compare_case(runner_peak.MIXED_BROWSER, mismatched)
                self.assertEqual(bad["verdict"], "failed")
                self.assertIn("guest work differs in pc", bad["reason"])
                browser_result["raw"] = {"peak": 110}
                bad = runner.compare_case(runner_peak.MIXED_BROWSER, browser_result)
                self.assertEqual(bad["verdict"], "failed")
                self.assertIn("Incomplete", bad["reason"])
                native_timer.assert_called_once()
                browser_timer.assert_called_once()


if __name__ == "__main__":
    unittest.main()

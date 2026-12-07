"""Check final FPS windows, workload evidence and protected comparisons."""

from copy import deepcopy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from final_performance import select_batch
from fps import execution, field_trace, final, final_reference, final_workload, selection

NS = field_trace.SECOND_NS
SOURCE = {"revision": "a" * 40, "worktree_sha256": "b" * 64, "dirty": True}


def case(name):
    return next(row for row in selection.CASES if row.id == name)


def trace(rate=100, seconds=24, start=80):
    return [[start + field, round(field * NS / rate)] for field in range(rate * seconds + 1)]


def mixed_engine(rate=100):
    return {
        "mode": "peak", "standard": "Pal", "halted": False, "warmup_fields": 32,
        "field_boundaries_ns": trace(rate),
        "guest_before": {"fields": 10, "work_loops": 200, "fault": 0},
        "guest_after": {"fields": 10 + rate * 24, "work_loops": 500_000, "fault": 0},
        "checkpoint": {
            "fields": 120, "emulated_ccks": 8_000_000, "height": 240, "width": 640, "pc": 4112,
            "guest": {"fields": 130, "work_loops": 10_000, "fault": 0},
        },
    }


def mixed_game(rate):
    boundaries = trace(rate)
    def progress(field):
        return {"field_number": field, "cck": field * 70000, "fault": 0,
                "fields": field - 1, "work_loops": field * 30}

    return {
        "generation": 2, "renderer": "Glow WebGL",
        "display": {"pixels_per_point": 1.0, "screen_scale": "Fit"},
        "boot_first": progress(15), "guest_before": progress(30), "guest_after": progress(boundaries[-1][0]),
        "field_boundaries_ns": boundaries,
        "sample": {"warmup_start_field": 48, "start_field": 80, "end_field": boundaries[-1][0],
                   "seconds": 24.0, "speed": 4.0},
    }


def floppy_game_write(pristine):
    points = trace()
    return {
        "workload": "write", "fullscreen": True, "scene_field": 24, "write_flushed": True,
        "renderer": "Glow WebGL", "display": {"pixels_per_point": 1.0, "screen_scale": "Fit"},
        "field_boundaries_ns": points,
        "external_adf": final_workload.disk_observations(pristine[:10752] + bytes(
            (index & 255) ^ 0xA5 for index in range(512)
        ) + pristine[11264:]),
        "browser_file": {"permission": "granted", "exclusive_writes_closed": 3},
        "sample": {
            "seconds": 24.0, "midpoint_seconds": 12.0, "fields": 2400, "fps": 100.0,
            **{name: {"field": points[offset][0], "ready": True,
                      "guest": {"marker": 0x4652, "transfers": count, "fault": 0}}
               for name, offset, count in (("start", 0, 3), ("midpoint", 1200, 30), ("end", 2400, 57))},
        },
    }


def prepared_with(cases, directory, *, reference=None):
    setups = {}
    for item in cases:
        inputs = {"protocol": dict(field_trace.PROTOCOL), "launch_mode": final.launch_mode(item),
                  "artifact": {"sha256": "binary"}}
        if item.platform == "browser":
            inputs["browser"] = {"version": "fixture-browser"}
        setups[item] = final.CaseSetup(directory / "executable", None, None, inputs)
    return final.Prepared(directory, SOURCE, execution.Settings(directory / "private.rom", None, None),
                          setups, cases, reference, "synthetic digest")


class FinalFpsTests(unittest.TestCase):
    def test_inventory_contains_all_cases_once_in_the_published_order(self):
        actual = [(row.id, row.platform, row.group) for row in select_batch() if row.backend == "fps"]
        expected = [(row.id, row.platform, row.group) for row in selection.CASES]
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
        self.assertEqual(final_workload.validate(final.MIXED_NATIVE, native)[0]["observed_fields"], 2400)
        self.assertEqual(final_workload.validate(final.MIXED_BROWSER, browser)[0]["observed_fields"], 2640)
        final_workload.verify_matching_work(native, browser)
        for key in ("emulated_ccks", "width", "height", "pc", "guest"):
            with self.subTest(key=key):
                bad = deepcopy(browser)
                bad["checkpoint"][key] = "mismatch"
                with self.assertRaisesRegex(ValueError, key):
                    final_workload.verify_matching_work(native, bad)

    def test_game_rejects_focus_input_and_the_peak_cap(self):
        browser = case("MX-FPS-04")
        raw = mixed_game(120)
        self.assertEqual(final_workload.validate(browser, raw)[0]["fps"], 120.0)
        for reason in ("Browser Game lost focus", "Browser Game received input"):
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                final_workload.validate(browser, {**raw, "error": reason})
        with self.assertRaisesRegex(ValueError, "190"):
            final_workload.validate(browser, mixed_game(190))
        native = case("MX-FPS-02")
        raw["interruption"] = {"event": "pointer_moved", "stage": "warmup"}
        with self.assertRaisesRegex(InterruptedError, "pointer_moved during warmup"):
            final_workload.validate(native, raw)

    def test_browser_game_write_requires_publication_and_correct_disk_in_both_halves(self):
        item = case("FL-FPS-08")
        pristine = bytes(880 * 1024)
        raw = floppy_game_write(pristine)
        self.assertEqual(final_workload.validate(item, raw, pristine)[0]["fps"], 100.0)
        invalid = (
            (("sample", "midpoint", "guest", "transfers"), 3, "did not advance in both halves"),
            (("sample", "end", "guest", "transfers"), 30, "did not advance in both halves"),
            (("sample", "midpoint", "guest", "fault"), 1, "recorded a fault"),
            (("sample", "midpoint", "field"), 1281, "do not match"),
            (("write_flushed",), False, "publication"),
            (("browser_file", "exclusive_writes_closed"), 0, "exclusive ADF writer"),
            (("external_adf", "scratch_sha256"), "bad", "512 expected scratch bytes"),
            (("external_adf", "prefix_sha256"), "bad", "outside the floppy scratch sector"),
        )
        for path, value, reason in invalid:
            with self.subTest(path=path):
                bad = deepcopy(raw)
                location = bad
                for key in path[:-1]:
                    location = location[key]
                location[path[-1]] = value
                with self.assertRaisesRegex(ValueError, reason):
                    final_workload.validate(item, bad, pristine)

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
            saved.write_bytes(pristine[:10752] + final_workload.floppy.WRITE_PATTERN + pristine[11264:])
            raw = floppy_game_write(pristine)
            raw.pop("external_adf")
            raw.update(boot_mode=execution.NATIVE_LIBRARY_BOOT_MODE, managed_disk=relative.as_posix())
            prepared = prepared_with([item], directory)
            inputs = {"workload": {"adf_sha256": execution.sha256(disposable)}}
            prepared.setups[item] = final.CaseSetup(directory / "executable", disposable, disposable, inputs)
            result = {}
            with (patch.object(prepared, "verify_inputs"),
                  patch.object(prepared, "native_measurement", return_value=raw)):
                prepared.observe(item, result)
            self.assertEqual(disposable.read_bytes(), pristine)
            self.assertEqual(result["raw"]["external_adf"], final_workload.disk_observations(saved.read_bytes()))
            self.assertEqual(final_workload.validate(item, raw, pristine)[0]["fps"], 100.0)
            with self.assertRaisesRegex(ValueError, "confirm a Library launch"):
                final_workload.validate(item, {**raw, "boot_mode": "manual-setup-df0"}, pristine)

    def test_approval_scope_unit_and_band_endpoints(self):
        inputs = {"protocol": dict(field_trace.PROTOCOL), "launch_mode": "native-uncapped",
                  "artifact": {"sha256": "candidate"}}
        reference = {"approved": True, "approval": "fixture decision", "unit": "fields/s",
                     "tolerance": 0.05, "fps": 100.0, "runtime": {},
                     "inputs": final_reference.compatibility(inputs)}
        for measured, verdict in ((95, "passed"), (105, "passed"), (94.999, "failed"), (105.001, "failed")):
            result = {"inputs": inputs, "runtime": {}, "peak": {"fps": measured}}
            final_reference.compare("case", result, reference, "fixture digest")
            self.assertEqual(result["verdict"], verdict)
            self.assertEqual(result["comparison"]["minimum_fps"], 95)
            self.assertEqual(result["comparison"]["maximum_fps"], 105)
        for change in ({"approved": False}, {"approval": ""}, {"unit": "seconds"}, {"tolerance": 0.10},
                       {"inputs": {**inputs, "launch_mode": "browser"}}, {"inputs": {"workload": "other"}},
                       {"inputs": {"build": {"local_overrides": True}}},
                       {"inputs": {"protocol": {**field_trace.PROTOCOL, "horizon_ns": 10 * NS}}}):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "peak FPS"):
                final_reference.validate("case", {**reference, **change}, inputs)
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "reference.json"
            original = json.dumps({"schema": 1, "cases": {"one": reference}}).encode()
            path.write_bytes(original)
            self.assertEqual(final_reference.load(path)[0], {"one": reference})
            self.assertEqual(path.read_bytes(), original)
            path.write_text('{"schema": 1, "cases": {"one": {}, "one": {}}}', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Duplicate"):
                final_reference.load(path)

    def test_missing_reference_fails_preflight_before_any_timer(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            with (patch.object(final, "REFERENCE", root / "missing.json"),
                  patch.object(final.Prepared, "run_case") as timer):
                with self.assertRaisesRegex(ValueError, "reference file is missing"):
                    final.prepare(root / "output", [final.MIXED_NATIVE])
                timer.assert_not_called()
                self.assertFalse((root / "output").exists())

    def test_reuse_checks_both_engine_traces_without_timing(self):
        with tempfile.TemporaryDirectory() as temporary:
            runner = prepared_with((final.MIXED_NATIVE, final.MIXED_BROWSER), Path(temporary))
            native, browser = mixed_engine(), mixed_engine(110)
            browser["browser_version"] = "fixture-browser"
            with (patch.object(runner, "verify_inputs"),
                  patch.object(runner, "native_measurement", return_value=native) as native_timer,
                  patch.object(runner, "browser_measurement", return_value=browser) as browser_timer):
                native_result = runner.run_case(final.MIXED_NATIVE)
                browser_result = runner.run_case(final.MIXED_BROWSER)
                self.assertEqual(native_result["verdict"], "measured")
                self.assertEqual(browser_result["verdict"], "measured")
                self.assertEqual(browser_result["native_support"]["source"], SOURCE)
                self.assertEqual(browser_result["native_support"]["raw"], native)
                self.assertEqual(runner.compare_case(final.MIXED_NATIVE, native_result)["verdict"], "measured")
                self.assertEqual(runner.compare_case(final.MIXED_BROWSER, browser_result)["verdict"], "measured")
                browser_result["raw"] = {"peak": 110}
                bad = runner.compare_case(final.MIXED_BROWSER, browser_result)
                self.assertEqual(bad["verdict"], "failed")
                self.assertIn("Incomplete", bad["reason"])
                native_timer.assert_called_once()
                browser_timer.assert_called_once()


if __name__ == "__main__":
    unittest.main()

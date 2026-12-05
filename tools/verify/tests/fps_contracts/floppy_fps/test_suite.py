"""Check what earns a floppy FPS pass without running wall-time samples."""

from contextlib import redirect_stdout
from copy import deepcopy
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

from cli import parse_args
from commands import select_phases
from fps import execution
from fps.floppy_fps import suite as fps
from fps.floppy_fps.browser import windowless as browser_engine
from fps.floppy_fps.native import windowless as native_engine
from verify import main as verify_main

from .fixtures import (
    ALL_CASES, COMMIT_CASES, MILESTONE_CASES,
    case_observations, compatibility, read_result,
)


class FloppyFpsTests(unittest.TestCase):
    def test_local_build_overrides_leave_an_otherwise_matching_reference_unverified(self):
        settings = compatibility("FD-FPS-01")
        settings["build"]["local_overrides"] = True
        row = {"fps": 100.0, "compatibility": settings}
        reference = {"reference_fps": 100.0, "compatibility": deepcopy(settings)}

        fps.compare(row, reference)

        self.assertEqual(row["fps"], 100.0)
        self.assertEqual(row["verdict"], "unverified")
        self.assertEqual(row["reason"], "FPS reference comparison requires the standard release settings.")

    def test_every_case_requires_an_inclusive_five_percent_band(self):
        for case in ALL_CASES:
            settings = compatibility(case)
            reference = {"reference_fps": 100.0, "compatibility": settings}
            for rate, expected in ((94.99, "failed"), (95.0, "passed"), (100.0, "passed"),
                                   (105.0, "passed"), (105.01, "failed")):
                with self.subTest(case=case, rate=rate):
                    row = {"fps": rate, "compatibility": settings}
                    fps.compare(row, reference)
                    self.assertEqual(row["verdict"], expected)
                    self.assertEqual(row["reference_fps"], 100.0)
                    if expected == "failed":
                        self.assertIn("more than 5%", row["reason"])

    def test_every_case_requires_a_reference_with_matching_settings(self):
        for case in ALL_CASES:
            settings = compatibility(case)
            reference = {"reference_fps": 100.0, "compatibility": settings}
            for change in (
                {"sampling": {"seconds": 2}},
                {"build": {"profile": "dev"}},
                {"workload": "another workload"},
            ):
                with self.subTest(case=case, changed=list(change)):
                    row = {"fps": 100.0, "compatibility": settings}
                    fps.compare(row, {**reference, "compatibility": {**settings, **change}})
                    self.assertEqual(row["verdict"], "unverified")
                    self.assertIn("incompatible", row["reason"])
                    self.assertNotIn("reference_fps", row)
            with self.subTest(case=case, reference_fps=0):
                row = {"fps": 100.0, "compatibility": settings}
                fps.compare(row, {**reference, "reference_fps": 0})
                self.assertEqual(row["verdict"], "unverified")
                self.assertIn("incompatible", row["reason"])
                self.assertNotIn("reference_fps", row)

    def test_game_feature_rename_requires_corresponding_reference_settings(self):
        for case in MILESTONE_CASES:
            for rate, expected in ((100, "passed"), (106, "failed"), (190, "failed")):
                raw = case_observations(case, rate)
                for feature in ("game-fps-benchmark", execution.GAME_FEATURE):
                    with self.subTest(case=case, rate=rate, feature=feature):
                        if rate == 190:
                            with self.assertRaisesRegex(ValueError, "playback limit"):
                                fps.validate_sample(case, raw)
                            continue
                        settings = compatibility(case)
                        build = settings["build"] = {"profile": "release", "features": [feature]}
                        observations = {"fps": fps.validate_sample(case, raw), "compatibility": settings}
                        reference = {"reference_fps": 100.0, "compatibility": deepcopy(settings)}
                        measured = observations.copy()
                        fps.compare(measured, reference)
                        self.assertEqual(measured["verdict"], expected)
                        if rate == 100:
                            other = (execution.GAME_FEATURE if feature == "game-fps-benchmark"
                                     else "game-fps-benchmark")
                            for change in ({"features": [other]}, {"features": [feature, "extra"]},
                                           {"profile": "dev"}):
                                altered = {**reference, "compatibility": {
                                    **settings, "build": {**build, **change}}}
                                measured = observations.copy()
                                fps.compare(measured, altered)
                                self.assertEqual(measured["verdict"], "unverified")

    def test_windowless_floppy_reports_fps_without_disk_geometry(self):
        for case in COMMIT_CASES:
            with self.subTest(case=case):
                raw = case_observations(case, 100)
                _, settings = fps.case_inputs(case, {})
                reference = {"reference_fps": 100, "compatibility": deepcopy(settings)}
                row = {"compatibility": settings}
                fps.record_observations(case, row, raw)
                fps.compare(row, reference)
                self.assertEqual(row["fps"], 100)
                self.assertEqual(row["verdict"], "passed")
                self.assertNotIn("geometry", row["compatibility"])
                self.assertNotIn("geometry", row["observations"])

    def test_incomplete_or_stalled_observations_do_not_pass(self):
        original = read_result()
        with self.assertRaisesRegex(KeyError, "sample"):
            fps.validate_sample("FD-FPS-01", {"error": None})
        for boundary in ("midpoint", "end"):
            changed = deepcopy(original)
            changed["sample"][boundary]["guest"]["fault"] = 1
            with self.assertRaisesRegex(ValueError, "recorded a fault"):
                fps.validate_sample("FD-FPS-01", changed)
        for previous, current in (("start", "midpoint"), ("midpoint", "end")):
            changed = deepcopy(original)
            sample = changed["sample"]
            sample[current]["guest"]["transfers"] = sample[previous]["guest"]["transfers"]
            with self.assertRaisesRegex(ValueError, "did not advance in both halves"):
                fps.validate_sample("FD-FPS-01", changed)
        changed = deepcopy(original)
        changed["sample"]["midpoint_seconds"] = 2.35
        with self.assertRaisesRegex(ValueError, "timely"):
            fps.validate_sample("FD-FPS-01", changed)
        self.assertEqual(fps.validate_sample("FD-FPS-01", original), 108.5)

    def test_game_requires_verified_fullscreen_scene_and_rates_below_cap(self):
        report = read_result(800)
        report.update(fullscreen=True, workload="read", scene_field=27,
                      display={"pixels_per_point": 1.0, "screen_scale": "Fit"}, renderer="Wgpu")
        with self.assertRaisesRegex(ValueError, "playback limit"):
            fps.validate_sample("FD-FPS-06", report)
        report["sample"] = read_result()["sample"]
        report["fullscreen"] = False
        with self.assertRaisesRegex(ValueError, "fullscreen workload and scene"):
            fps.validate_sample("FD-FPS-06", report)
        report["fullscreen"] = True
        self.assertEqual(fps.validate_sample("FD-FPS-06", report), 108.5)

    def test_game_write_checks_every_scratch_byte_and_the_rest_of_the_disposable_disk(self):
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "source.adf"
            disposable = Path(directory) / "private.adf"
            template = bytes([0x3C]) * 901120
            source.write_bytes(template)
            start, end = 21 * 512, 22 * 512
            expected = bytes((index % 256) ^ 0xA5 for index in range(512))
            disk = bytearray(template[:start] + expected + template[end:])
            disposable.write_bytes(disk)
            fps.check_game_write(disposable, source)
            disk[end - 1] ^= 1
            disposable.write_bytes(disk)
            with self.assertRaisesRegex(ValueError, "all 512"):
                fps.check_game_write(disposable, source)
            disk[end - 1] ^= 1
            disk[end] ^= 1
            disposable.write_bytes(disk)
            with self.assertRaisesRegex(ValueError, "outside"):
                fps.check_game_write(disposable, source)
            self.assertEqual(source.read_bytes(), template)

    def test_idle_samples_reject_invalid_drive_state_at_each_boundary(self):
        for case, field, invalid in (
            ("FD-FPS-03", "angle_end", 51),
            ("FD-FPS-04", "ready", False),
            ("FD-FPS-04", "disk_dma_disabled", False),
            ("FD-FPS-04", "angle_end", 50),
            ("FD-FPS-05", "inserted", True),
            ("FD-FPS-05", "index_high", False),
            ("FD-FPS-05", "data_high", False),
        ):
            for boundary in ("state_at_start", "state_at_end"):
                with self.subTest(case=case, boundary=boundary, field=field):
                    raw = case_observations(case, 100)
                    raw[boundary][field] = invalid
                    with self.assertRaisesRegex(ValueError, f"Incorrect DF0 state at {boundary}"):
                        fps.validate_sample(case, raw)

    def test_combined_selection_uses_distinct_references_for_the_same_case_id(self):
        case = "FD-FPS-01"
        native = compatibility(case)
        browser = {"version": "fixture"}
        _, browser_compatibility = fps.case_inputs(case, {})
        browser_compatibility.update(platform="browser", browser=browser)
        source = {"revision": "test"}
        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO()):
            root = Path(temporary)
            native_path = root / "native.json"
            browser_path = root / "browser.json"
            native_path.write_text(json.dumps({"schema": 1, "cases": {
                case: {"reference_fps": 100.0, "compatibility": native},
            }}), encoding="utf-8")

            modules = {"playwright.sync_api": SimpleNamespace(sync_playwright=Mock())}
            with (patch.dict(sys.modules, modules),
                  patch.object(fps, "TEMP_ROOT", root / "legacy"),
                  patch.object(execution, "TEMP_ROOT", root / "samples"),
                  patch.object(execution, "source_identity", return_value=source),
                  patch.object(fps, "source_identity", return_value=source),
                  patch.object(fps, "REFERENCE", native_path),
                  patch.object(fps, "BROWSER_REFERENCE", browser_path),
                  patch.object(fps, "build_settings", return_value={}),
                  patch.object(fps, "wasm_build_settings", return_value={}),
                  patch.object(fps, "optional_path", return_value=None),
                  patch.object(native_engine, "build_example", return_value="engine"),
                  patch.object(browser_engine, "browser_worker",
                               return_value=(read_result(500), browser, "digest")) as worker,
                  patch.object(fps, "measure",
                               side_effect=lambda _case, row, *_: row.update(
                                   compatibility=native, fps=100, observations=read_result(440),
                               ))):
                _, args = parse_args(["test", "fps", case, "engine", "--platform", "all"])
                _, group = select_phases(args, results_dir=root)[0]
                argv = group[0][1][2:]
                output = root / f"fps/floppy_fps-{case}-both.json"
                self.assertEqual(verify_main(argv), 1)
                report = json.loads(output.read_text(encoding="utf-8"))
                self.assertEqual((report["schema"], report["suite"], report["selector"], report["platform"]),
                                 (1, "floppy_fps", case, "both"))
                missing = report["cases"][case]
                self.assertEqual(missing["native"]["verdict"], "passed")
                self.assertEqual(missing["browser"]["verdict"], "unverified")
                for change in ({}, {"platform": "native"}, {"browser": {"version": "other"}},
                               {"sampling": {"seconds": 2}}):
                    with self.subTest(change=change):
                        browser_path.write_text(json.dumps({"schema": 1, "cases": {
                            case: {"reference_fps": 115.0, "compatibility": {**browser_compatibility, **change}},
                        }}), encoding="utf-8")
                        self.assertEqual(verify_main(argv), int(bool(change)))
                        rows = json.loads(output.read_text(encoding="utf-8"))["cases"][case]
                        self.assertEqual(rows["native"]["reference_fps"], 100.0)
                        if change:
                            self.assertEqual(rows["browser"]["verdict"], "unverified")
                            self.assertNotIn("reference_fps", rows["browser"])
                        else:
                            self.assertEqual(rows["browser"]["reference_fps"], 115.0)
                self.assertEqual([call.args[-1] for call in worker.call_args_list], ["read"] * 5)

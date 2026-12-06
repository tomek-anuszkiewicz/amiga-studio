"""Check what earns a floppy FPS pass without running wall-time samples."""

from contextlib import redirect_stdout
from copy import deepcopy
import hashlib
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
from fps.floppy_fps.browser import window as browser_game, windowless as browser_engine
from fps.floppy_fps.native import window as native_game, windowless as native_engine
from verify import main as verify_main

from .fixtures import (
    COMMIT_CASES, FLOPPY_CASES, GAME_CASES,
    case_observations, compatibility, read_result,
)


class FloppyFpsTests(unittest.TestCase):
    def test_local_build_overrides_leave_an_otherwise_matching_reference_unverified(self):
        settings = compatibility("FL-FPS-01")
        settings["build"]["local_overrides"] = True
        row = {"fps": 100.0, "compatibility": settings}
        reference = {"reference_fps": 100.0, "compatibility": deepcopy(settings)}

        fps.compare(row, reference)

        self.assertEqual(row["fps"], 100.0)
        self.assertEqual(row["verdict"], "unverified")
        self.assertEqual(row["reason"], "FPS reference comparison requires the standard release settings.")

    def test_every_case_requires_an_inclusive_five_percent_band(self):
        for case, _, _, _ in FLOPPY_CASES:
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
        for case, _, _, _ in FLOPPY_CASES:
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
        for case in sorted(GAME_CASES):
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
            fps.validate_sample("FL-FPS-01", {"error": None})
        for boundary in ("midpoint", "end"):
            changed = deepcopy(original)
            changed["sample"][boundary]["guest"]["fault"] = 1
            with self.assertRaisesRegex(ValueError, "recorded a fault"):
                fps.validate_sample("FL-FPS-01", changed)
        for previous, current in (("start", "midpoint"), ("midpoint", "end")):
            changed = deepcopy(original)
            sample = changed["sample"]
            sample[current]["guest"]["transfers"] = sample[previous]["guest"]["transfers"]
            with self.assertRaisesRegex(ValueError, "did not advance in both halves"):
                fps.validate_sample("FL-FPS-01", changed)
        changed = deepcopy(original)
        changed["sample"]["midpoint_seconds"] = 2.35
        with self.assertRaisesRegex(ValueError, "timely"):
            fps.validate_sample("FL-FPS-01", changed)
        self.assertEqual(fps.validate_sample("FL-FPS-01", original), 108.5)

    def test_game_requires_verified_fullscreen_scene_and_rates_below_cap(self):
        report = read_result(800)
        report.update(fullscreen=True, workload="read", scene_field=27,
                      display={"pixels_per_point": 1.0, "screen_scale": "Fit"}, renderer="Wgpu")
        with self.assertRaisesRegex(ValueError, "playback limit"):
            fps.validate_sample("FL-FPS-02", report)
        report["sample"] = read_result()["sample"]
        report["fullscreen"] = False
        with self.assertRaisesRegex(ValueError, "fullscreen workload and scene"):
            fps.validate_sample("FL-FPS-02", report)
        report["fullscreen"] = True
        self.assertEqual(fps.validate_sample("FL-FPS-02", report), 108.5)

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
            ("FL-FPS-09", "angle_end", 51),
            ("FL-FPS-11", "ready", False),
            ("FL-FPS-11", "disk_dma_disabled", False),
            ("FL-FPS-11", "angle_end", 50),
            ("FL-FPS-13", "inserted", True),
            ("FL-FPS-13", "index_high", False),
            ("FL-FPS-13", "data_high", False),
        ):
            for boundary in ("state_at_start", "state_at_end"):
                with self.subTest(case=case, boundary=boundary, field=field):
                    raw = case_observations(case, 100)
                    raw[boundary][field] = invalid
                    with self.assertRaisesRegex(ValueError, f"Incorrect DF0 state at {boundary}"):
                        fps.validate_sample(case, raw)

    def test_all_floppy_ids_run_the_mapped_workload_on_their_own_platform(self):
        source = {"revision": "fixture"}
        browser = {"version": "fixture"}
        rom_bytes = b"fixture Kickstart"
        scratch_start = 21 * 512
        scratch_end = scratch_start + 512
        expected_scratch = bytes(index % 256 ^ 0xA5 for index in range(512))

        def digest(data):
            return hashlib.sha256(data).hexdigest()

        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO()):
            root = Path(temporary)
            fixtures = root / "fixtures"
            fixtures.mkdir()
            programs = {workload: workload.encode() for _, _, _, workload in FLOPPY_CASES}
            disks = {"read": b"R" * (scratch_end + 1), "write": b"W" * (scratch_end + 1)}
            for workload, data in programs.items():
                (fixtures / f"{workload}.bin").write_bytes(data)
            for workload, data in disks.items():
                (fixtures / f"{workload}.adf").write_bytes(data)
            executable = root / "executable"
            executable.write_bytes(b"fixture executable")
            with (patch.dict(sys.modules, {"playwright.sync_api": SimpleNamespace(sync_playwright=Mock())}),
                  patch.object(fps, "FIXTURES", fixtures),
                  patch.object(fps, "source_identity", return_value=source),
                  patch.object(fps, "build_settings", return_value={}),
                  patch.object(fps, "wasm_build_settings", return_value={}),
                  patch.object(fps, "read_kickstart", return_value=rom_bytes) as read_rom,
                  patch.object(fps, "optional_path", return_value=None),
                  patch.object(fps, "build_game", return_value=executable),
                  patch.object(native_engine, "build_example", return_value=executable)):
                for index, (case, platform, group, workload) in enumerate(FLOPPY_CASES):
                    with self.subTest(case=case):
                        rate = 100 + index
                        raw = case_observations(case, rate)
                        game = group == "game"
                        adf_name = "write" if workload == "write" else "read"
                        _, compatibility = fps.case_inputs(case, {})
                        if platform == "browser":
                            compatibility.update(platform="browser", browser=browser)
                        if game:
                            compatibility["workload"]["rom_sha256"] = digest(rom_bytes)
                            compatibility["display"] = {
                                "speed": 4, "renderer": raw["renderer"], "settings": raw["display"],
                                "fullscreen": True,
                            }

                        def game_observations(disposable, rom, name):
                            self.assertEqual(name, workload)
                            self.assertEqual(rom.read_bytes(), rom_bytes)
                            self.assertEqual(disposable.name, f"{adf_name}.adf")
                            self.assertEqual(disposable.parent.name, case)
                            disk = disposable.read_bytes()
                            self.assertEqual(disk, disks[adf_name])
                            if workload == "write":
                                disposable.write_bytes(disk[:scratch_start] + expected_scratch + disk[scratch_end:])
                            return raw

                        def native_observations(_executable, disposable, rom, name):
                            self.assertEqual(name, workload)
                            self.assertEqual(rom.read_bytes(), rom_bytes)
                            self.assertEqual(disposable.parent.name, case)
                            disk = disposable.read_bytes()
                            self.assertEqual(disk, disks[adf_name])
                            relative = Path("library") / "FPS workload" / "disks" / disposable.name
                            managed = disposable.parent / "game" / relative
                            managed.parent.mkdir(parents=True)
                            if workload == "write":
                                disk = disk[:scratch_start] + expected_scratch + disk[scratch_end:]
                            managed.write_bytes(disk)
                            return {**raw, "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE,
                                    "managed_disk": str(relative)}

                        def browser_observations(row, _artifacts, _executable, rom, disposable, name, **_):
                            row.update(artifact_sha256="wasm digest")
                            row["compatibility"]["browser"] = browser
                            return {**game_observations(disposable, rom, name), "browser_file": {
                                "permission": "granted", "exclusive_writes_closed": int(workload == "write"),
                            }}

                        reference = {case: {"compatibility": compatibility, "reference_fps": rate}}
                        read_rom.reset_mock()
                        with (patch.object(fps, "reference_data", return_value=reference) as load_reference,
                              patch.object(native_engine, "measure", return_value=raw) as native_headless,
                              patch.object(browser_engine, "browser_worker",
                                           return_value=(raw, browser, "wasm digest")) as browser_headless,
                              patch.object(native_game, "measure", side_effect=native_observations)
                              as native_window,
                              patch.object(browser_game, "measure", side_effect=browser_observations)
                              as browser_window):
                            rows = fps.measure_cases([case], root / case, source, platform=platform)

                        load_reference.assert_called_once_with(fps.REFERENCE if platform == "native"
                                                              else fps.BROWSER_REFERENCE)
                        adapters = {("native", "engine"): native_headless, ("browser", "engine"): browser_headless,
                                    ("native", "game"): native_window, ("browser", "game"): browser_window}
                        for target, adapter in adapters.items():
                            if target == (platform, group):
                                adapter.assert_called_once()
                                self.assertEqual(adapter.call_args.args[-1], workload)
                            else:
                                adapter.assert_not_called()
                        self.assertEqual(read_rom.call_count, int(game))
                        self.assertEqual(tuple(rows), (case,))
                        row = rows[case]
                        self.assertEqual((row["verdict"], row["fps"], row["reference_fps"]), ("passed", rate, rate))
                        self.assertEqual(row["workload"], workload)
                        media = row["compatibility"]["workload"]
                        self.assertEqual(media["program_sha256"], digest(programs[workload]))
                        self.assertEqual(media["adf_sha256"], digest(disks[adf_name]))
                        boot_mode = "direct-chip-ram"
                        if game:
                            boot_mode = (execution.NATIVE_LIBRARY_BOOT_MODE if platform == "native"
                                         else "manual-setup-df0")
                        self.assertEqual(media["boot_mode"], boot_mode)
                        if game and platform == "native":
                            self.assertIs(row["original_unchanged"], True)
                            self.assertEqual((root / case / case / f"{adf_name}.adf").read_bytes(),
                                             disks[adf_name])
                        if game and workload == "write":
                            self.assertIs(row["scratch_matches"], True)
                        self.assertEqual((fixtures / f"{adf_name}.adf").read_bytes(), disks[adf_name])

    def test_native_floppy_reports_manual_predecessor_reference_as_incompatible(self):
        for case in ("FL-FPS-02", "FL-FPS-06"):
            with self.subTest(case=case):
                _, actual = fps.case_inputs(case, {})
                approved = {**actual, "workload": {**actual["workload"], "boot_mode": "manual-setup-df0"}}
                row = {"fps": 125.0, "compatibility": actual}
                fps.compare(row, {"reference_fps": 125.0, "compatibility": approved})
                self.assertEqual(row["verdict"], "unverified")
                self.assertEqual(row["reason"], "The approved FPS reference is incompatible.")

    def test_internal_dispatch_rejects_an_id_for_the_opposing_platform_before_preparation(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary) / "samples"
            for case, platform in (("FL-FPS-01", "browser"), ("FL-FPS-03", "native")):
                with self.subTest(case=case), self.assertRaisesRegex(ValueError, f"cannot run on {platform}"):
                    fps.measure_cases([case], directory, {}, platform=platform)
            self.assertFalse(directory.exists())
            with self.assertRaisesRegex(ValueError, "cannot run on native"):
                fps.measure("FL-FPS-03", {}, directory, {}, None, None)
            with self.assertRaisesRegex(ValueError, "cannot run on browser"):
                fps.measure_browser("FL-FPS-01", {}, directory, {}, None, None, None)

    def test_combined_floppy_engines_use_their_own_case_reference(self):
        native_case, browser_case = "FL-FPS-01", "FL-FPS-03"
        native = compatibility(native_case)
        browser = {"version": "fixture"}
        browser_engines = {workload: case for case, platform, group, workload in FLOPPY_CASES
                           if platform == "browser" and group == "engine"}
        _, browser_compatibility = fps.case_inputs(browser_case, {})
        browser_compatibility.update(platform="browser", browser=browser)
        source = {"revision": "test"}
        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO()):
            root = Path(temporary)
            native_path = root / "native.json"
            browser_path = root / "browser.json"
            native_path.write_text(json.dumps({"schema": 1, "cases": {
                native_case: {"reference_fps": 100.0, "compatibility": native},
            }}), encoding="utf-8")

            def browser_sample(_artifacts, _executable, workload):
                rate = 115 if workload == "read" else 100
                return case_observations(browser_engines[workload], rate), browser, "digest"

            modules = {"playwright.sync_api": SimpleNamespace(sync_playwright=Mock())}
            with (patch.dict(sys.modules, modules),
                  patch.object(execution, "TEMP_ROOT", root / "samples"),
                  patch.object(execution, "source_identity", return_value=source),
                  patch.object(fps, "source_identity", return_value=source),
                  patch.object(fps, "REFERENCE", native_path),
                  patch.object(fps, "BROWSER_REFERENCE", browser_path),
                  patch.object(fps, "build_settings", return_value={}),
                  patch.object(fps, "wasm_build_settings", return_value={}),
                  patch.object(fps, "optional_path", return_value=None),
                  patch.object(native_engine, "build_example", return_value="engine"),
                  patch.object(browser_engine, "browser_worker", side_effect=browser_sample) as worker,
                  patch.object(fps, "measure",
                               side_effect=lambda case, row, *_: row.update(
                                   compatibility=compatibility(case), fps=100,
                                   observations=case_observations(case, 100),
                               ))):
                _, args = parse_args(["test", "fps", "floppy_fps", "engine", "--platform", "all"])
                _, group = select_phases(args, results_dir=root)[0]
                argv = group[0][1][2:]
                output = root / "fps/floppy_fps-engine-both.json"
                self.assertEqual(verify_main(argv), 1)
                report = json.loads(output.read_text(encoding="utf-8"))
                self.assertEqual((report["schema"], report["suite"], report["selector"], report["platform"]),
                                 (1, "floppy_fps", "engine", "both"))
                self.assertEqual(report["cases"][native_case]["native"]["verdict"], "passed")
                self.assertEqual(report["cases"][browser_case]["browser"]["verdict"], "unverified")
                for change in ({}, {"platform": "native"}, {"browser": {"version": "other"}},
                               {"sampling": {"seconds": 2}}):
                    with self.subTest(change=change):
                        browser_path.write_text(json.dumps({"schema": 1, "cases": {
                            browser_case: {"reference_fps": 115.0,
                                           "compatibility": {**browser_compatibility, **change}},
                        }}), encoding="utf-8")
                        self.assertEqual(verify_main(argv), 1)
                        rows = json.loads(output.read_text(encoding="utf-8"))["cases"]
                        self.assertEqual(rows[native_case]["native"]["reference_fps"], 100.0)
                        browser_row = rows[browser_case]["browser"]
                        if change:
                            self.assertEqual(browser_row["verdict"], "unverified")
                            self.assertNotIn("reference_fps", browser_row)
                        else:
                            self.assertEqual(browser_row["verdict"], "passed")
                            self.assertEqual(browser_row["reference_fps"], 115.0)
                self.assertEqual([call.args[-1] for call in worker.call_args_list], list(browser_engines) * 5)

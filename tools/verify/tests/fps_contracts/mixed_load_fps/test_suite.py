"""The score uses the median and preserves the approved references."""

import contextlib
from copy import deepcopy
import hashlib
import io
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, patch

from kickstart_fixtures import ALTERED_ROM, MATCHING_ROM, ROM_BYTES, ROM_PATH, write_manifest

import verify
from cli import parse_args
from commands import select_phases
from fps import execution
from fps_contracts.fixtures import copy_verifier
from fps.mixed_load_fps import suite as fps
from fps.mixed_load_fps.browser import window
from fps.mixed_load_fps.suite import (
    CASES,
    GAME_CASES,
    SCHEMA,
    compare_results,
    game_media_identity,
    game_sample,
    measure,
    record_game_sample,
    validate_samples,
    verify_matching_work,
)

from .fixtures import game_run, supply_rom


def running_case(case, rates=(120, 100, 10)):
    row = {"compatibility": {"sampling": {"fields": 120}}}
    if case in GAME_CASES:
        row["compatibility"]["sampling"] = {
            "seconds": 10, "speed": 4, "metric": "completed-emulated-fields",
        }
        for rate in rates:
            count = math.ceil(rate * 10)
            record_game_sample(row, game_run(count, count / rate))
    else:
        row["samples"] = validate_samples([{"count": round(rate * 100), "seconds": 100}
                                           for rate in rates])
    return row


class MixedLoadFpsTests(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.path = Path(directory) / "reference.json"
        self.cases = {key: running_case(key) for key in CASES}
        self.references = {key: {"reference_fps": 100, "tolerance": 0.05,
                                 "compatibility": row["compatibility"].copy()}
                           for key, row in self.cases.items()}

    def save_reference(self, schema=SCHEMA):
        content = json.dumps({"schema": schema, "cases": self.references})
        self.path.write_text(content, encoding="utf-8")
        return content.encode()

    def compare(self):
        return compare_results({"schema": SCHEMA, "cases": self.cases}, self.path)

    def test_local_build_overrides_leave_an_otherwise_matching_reference_unverified(self):
        case = "MX-FPS-01"
        build = {"profile": "release", "local_overrides": True}
        self.cases[case]["compatibility"]["build"] = build
        self.references[case]["compatibility"]["build"] = build.copy()
        self.save_reference()

        rows, passed = self.compare()

        self.assertFalse(passed)
        self.assertEqual(rows[case]["median_fps"], 100)
        self.assertEqual(rows[case]["verdict"], "unverified")
        self.assertEqual(rows[case]["reason"], "FPS reference comparison requires the standard release settings.")

    def test_public_game_selection_reports_missing_firmware_from_a_fresh_process(self):
        root = self.path.parent
        copy_verifier(root)
        write_manifest(root)
        environment = {name: value for name, value in os.environ.items()
                       if name.upper() != "PYTHONPATH" and not name.startswith("AMIGA_TEST_")}
        command = [sys.executable, "-B", "tools/verify/verify.py", "test", "fps", "mixed_load_fps", "game"]
        attempt = subprocess.run(command, cwd=root, env=environment, capture_output=True,
                                 encoding="utf-8", errors="replace", timeout=15)
        self.assertEqual(attempt.returncode, 1, attempt.stdout + attempt.stderr)
        self.assertIn("must be a readable 262144-byte Kickstart 1.3 ROM", attempt.stdout + attempt.stderr)
        self.assertNotIn("ModuleNotFoundError", attempt.stdout + attempt.stderr)
        self.assertFalse((root / ".agent/tmp/mixed-load-fps/game.json").exists())

    def test_engine_comparison_requires_both_selected_cases_and_the_recorded_launch_mode(self):
        self.references["MX-FPS-03"]["compatibility"]["browser"] = {"headless": False}
        self.cases["MX-FPS-03"]["compatibility"]["browser"] = {"headless": True}
        content = self.save_reference()
        report = {"schema": SCHEMA, "cases": {key: self.cases[key] for key in ("MX-FPS-01", "MX-FPS-03")}}
        rows, passed = compare_results(report, self.path, scope="engine")
        self.assertFalse(passed)
        self.assertEqual(list(rows), ["MX-FPS-01", "MX-FPS-03"])
        self.assertEqual(rows["MX-FPS-01"]["verdict"], "passed")
        self.assertEqual(rows["MX-FPS-03"]["verdict"], "unverified")
        self.assertEqual(rows["MX-FPS-03"]["reason"], "Reference settings are incompatible")
        self.assertEqual(rows["MX-FPS-03"]["median_fps"], 100)
        self.assertEqual(self.path.read_bytes(), content)

        self.references["MX-FPS-03"]["compatibility"]["browser"] = {"headless": True}
        self.save_reference()
        self.assertTrue(compare_results(report, self.path, scope="engine")[1])
        self.assertFalse(compare_results(report, self.path)[1])
        del report["cases"]["MX-FPS-03"]
        rows, passed = compare_results(report, self.path, scope="engine")
        self.assertFalse(passed)
        self.assertEqual(rows["MX-FPS-03"]["reason"], "No complete measurement")

    def test_both_tolerance_edges_pass_and_excess_in_either_direction_fails(self):
        content = self.save_reference()
        self.cases["MX-FPS-01"] = running_case("MX-FPS-01", (120, 95, 10))
        self.cases["MX-FPS-03"] = running_case("MX-FPS-03", (200, 105, 10))
        rows, passed = self.compare()
        self.assertTrue(passed)
        self.assertEqual(len(rows), 4)
        self.assertEqual(rows["MX-FPS-01"]["median_fps"], 95)
        self.assertEqual(rows["MX-FPS-01"]["minimum_fps"], 95)
        self.assertEqual(rows["MX-FPS-01"]["change_percent"], -5)
        self.assertEqual(rows["MX-FPS-03"]["median_fps"], 105)
        self.assertEqual(rows["MX-FPS-03"]["maximum_fps"], 105)
        self.assertEqual(rows["MX-FPS-03"]["change_percent"], 5)

        self.cases["MX-FPS-01"] = running_case("MX-FPS-01", (120, 94.99, 10))
        self.cases["MX-FPS-03"] = running_case("MX-FPS-03", (120, 105.01, 10))
        rows, passed = self.compare()
        self.assertFalse(passed)
        self.assertEqual([row["verdict"] for row in rows.values()],
                         ["failed", "passed", "failed", "passed"])
        self.assertAlmostEqual(rows["MX-FPS-01"]["change_percent"], -5.01)
        self.assertAlmostEqual(rows["MX-FPS-03"]["change_percent"], 5.01)
        self.assertIn("5.010% below reference", rows["MX-FPS-01"]["reason"])
        self.assertIn("5.010% above reference", rows["MX-FPS-03"]["reason"])
        self.assertEqual(self.path.read_bytes(), content)

    def test_missing_and_incompatible_references_keep_measured_rates_unverified(self):
        rows, passed = self.compare()
        self.assertFalse(passed)
        for row in rows.values():
            self.assertEqual(row["verdict"], "unverified")
            self.assertEqual(row["median_fps"], 100)
            self.assertIsNone(row["change_percent"])
            self.assertEqual(row["reason"], "Reference file is missing")
        self.assertFalse(self.path.exists())
        del self.references["MX-FPS-03"]
        self.references["MX-FPS-04"]["compatibility"]["sampling"] = {
            "seconds": 10, "speed": 1, "metric": "drawing-submissions",
        }
        content = self.save_reference()
        rows, passed = self.compare()
        self.assertFalse(passed)
        self.assertEqual([row["verdict"] for row in rows.values()],
                         ["passed", "passed", "unverified", "unverified"])
        self.assertEqual(rows["MX-FPS-03"]["median_fps"], 100)
        self.assertEqual(rows["MX-FPS-04"]["reference_fps"], 100)
        self.assertIsNone(rows["MX-FPS-04"]["change_percent"])
        self.assertEqual(rows["MX-FPS-04"]["reason"], "Reference settings are incompatible")
        self.assertEqual(self.path.read_bytes(), content)

    def test_game_feature_rename_requires_corresponding_reference_settings(self):
        for case in GAME_CASES:
            for rate, expected in ((100, "passed"), (106, "failed"), (190, "failed")):
                for feature in ("game-fps-benchmark", execution.GAME_FEATURE):
                    with self.subTest(case=case, rate=rate, feature=feature):
                        row = running_case(case, (rate,) * 3)
                        recorded = row["compatibility"]
                        build = recorded["build"] = {"profile": "release", "features": [feature]}
                        reference = {"reference_fps": 100, "tolerance": 0.05,
                                     "compatibility": deepcopy(recorded)}
                        guarded = fps.game_cap_warning(case, row["samples"])
                        result = fps.compare_case(case, row, reference, cap_warning=guarded)
                        self.assertEqual(result["verdict"], expected)
                        if rate == 190:
                            self.assertIsNone(result["reference_fps"])
                            self.assertIn("reached 190", result["reason"])
                        elif rate == 100:
                            other = (execution.GAME_FEATURE if feature == "game-fps-benchmark"
                                     else "game-fps-benchmark")
                            for change in ({"features": [other]}, {"features": [feature, "extra"]},
                                           {"profile": "dev"}):
                                altered = {**reference, "compatibility": {
                                    **recorded, "build": {**build, **change}}}
                                result = fps.compare_case(case, row, altered)
                                self.assertEqual(result["verdict"], "unverified")

    def test_browser_builds_record_the_module_digest_without_the_launcher_digest(self):
        root = self.path.parent
        launcher = root / "tools/web.py"
        program = root / "program.bin"
        program.write_bytes(b"fixture program")
        adf = root / "scene.adf"
        adf.write_bytes(b"fixture disk")
        browser_cases = {
            "MX-FPS-03": ("machine_loop_bg.wasm", b"fixture worker Wasm"),
            "MX-FPS-04": ("gui_bg.wasm", b"fixture GUI Wasm"),
        }
        stale = {"TRUNK_CONFIG": "old-config.toml", "TRUNK_BUILD_EXAMPLE": "old-example",
                 "TRUNK_BUILD_FEATURES": "old-feature", "TRUNK_BUILD_DIST": "old-dist",
                 "TRUNK_SKIP_VERSION_CHECK": "false"}
        builds = {}

        def record_command(args, **options):
            if args[0] in {"rustc", "cargo", "trunk"}:
                return f"{args[0]} fixture version"
            env = options["env"]
            dist = Path(env["TRUNK_BUILD_DIST"])
            builds[dist.name] = (args, {name: env[name] for name in stale if name in env})
            module, contents = browser_cases[dist.name]
            dist.mkdir()
            (dist / module).write_bytes(contents)
            self.assertTrue(options["windows_process_tree"])
            return ""

        machine_report = {
            "mode": "bench", "standard": "Pal", "warmup_fields": 32, "fields_per_series": 120,
            "emulated_ccks_per_series": 500, "height": 256, "width": 320, "pc": 4096,
            "guest_before": {"fault": 0, "fields": 1, "work_loops": 10},
            "guest_after": {"fault": 0, "fields": 2, "work_loops": 20},
            "series_seconds": [1.2, 1.2, 1.2],
        }
        modules = {
            "playwright.sync_api": SimpleNamespace(sync_playwright=contextlib.nullcontext),
            "browser_test_server": SimpleNamespace(serve_distribution=contextlib.nullcontext),
        }
        native = {**self.cases["MX-FPS-01"], "raw": machine_report}
        settings = execution.Settings(root / "fixture.rom", None, MATCHING_ROM)
        with (
            patch.dict(sys.modules, modules),
            patch.object(sys, "path", sys.path.copy()),
            patch.dict(os.environ, stale),
            patch.object(fps, "REPO_ROOT", root),
            patch.object(fps, "PROGRAM", program),
            patch.object(fps, "ADF", adf),
            patch.object(fps, "command", side_effect=record_command),
            patch.object(execution, "chromium",
                         return_value=contextlib.nullcontext(SimpleNamespace(version="fixture"))) as launch,
            patch.object(execution, "command", side_effect=record_command),
            patch.object(execution.importlib.metadata, "version", return_value="fixture"),
            patch.object(execution, "browser_bench", return_value=machine_report),
            patch.object(window, "browser_game", return_value=game_run(1000, 10)) as game,
        ):
            for case in browser_cases:
                row = {}
                measure(row, case, root, settings, native)
                self.cases[case] = row
            self.assertEqual({name: os.environ[name] for name in stale}, stale)
            self.assertEqual([call.args[2] for call in game.call_args_list], [MATCHING_ROM] * fps.SERIES)
            self.assertEqual([call.kwargs for call in launch.call_args_list],
                             [{"headless": True}, {"headless": False}])

        self.assertEqual(set(builds), set(browser_cases))
        for case, (_, contents) in browser_cases.items():
            with self.subTest(case=case):
                args, env = builds[case]
                self.assertEqual(args, [sys.executable, str(launcher), "build"])
                expected_env = {"TRUNK_BUILD_DIST": str(root / case), "TRUNK_SKIP_VERSION_CHECK": "true"}
                if case == "MX-FPS-03":
                    config_path = root / "MX-FPS-03.toml"
                    expected_env.update(TRUNK_CONFIG=str(config_path), TRUNK_BUILD_EXAMPLE="mixed_load_fps_wasm")
                    self.assertEqual(tomllib.loads(config_path.read_text(encoding="utf-8")), {
                        "build": {
                            "target": (root / "tests/fps/mixed_load_fps/benchmark/browser/mixed_load_fps.html").as_posix(),
                            "filehash": False, "inject_scripts": False,
                        },
                    })
                else:
                    expected_env["TRUNK_BUILD_FEATURES"] = "fps-benchmark"
                self.assertEqual(env, expected_env)
                row = self.cases[case]
                self.assertEqual(row["artifact_sha256"], hashlib.sha256(contents).hexdigest())
                self.assertEqual(row["compatibility"]["browser"]["headless"], case == "MX-FPS-03")
                self.assertNotIn("web_pipeline_sha256", row["compatibility"]["build"])
                self.assertNotIn("host", row["compatibility"])
                self.references[case]["compatibility"] = deepcopy(row["compatibility"])

        content = self.save_reference()
        compared, passed = self.compare()
        self.assertTrue(passed)
        self.assertTrue(all(row["change_percent"] == 0 for row in compared.values()))
        self.assertEqual(self.path.read_bytes(), content)

    def test_historical_browser_launcher_digests_are_ignored_for_comparison(self):
        for measurement_digest, reference_digest in (
            (None, None), ("0" * 64, None), (None, "1" * 64), ("0" * 64, "1" * 64),
        ):
            with self.subTest(measurement_digest=measurement_digest, reference_digest=reference_digest):
                for case in ("MX-FPS-03", "MX-FPS-04"):
                    build = {"trunk": "trunk 0.22.2", "target": "wasm32-unknown-unknown"}
                    self.cases[case]["compatibility"]["build"] = build.copy()
                    self.references[case]["compatibility"]["build"] = build.copy()
                    if measurement_digest is not None:
                        self.cases[case]["compatibility"]["build"]["web_pipeline_sha256"] = measurement_digest
                    if reference_digest is not None:
                        self.references[case]["compatibility"]["build"]["web_pipeline_sha256"] = reference_digest

                content = self.save_reference()
                saved = deepcopy(self.cases)
                compared, passed = self.compare()
                self.assertTrue(passed)
                for case, row in compared.items():
                    self.assertEqual(row["verdict"], "passed")
                    self.assertEqual(row["median_fps"], 100)
                    self.assertEqual(row["change_percent"], 0)
                    self.assertEqual(row["compatibility"], saved[case]["compatibility"])
                self.assertEqual(self.cases, saved)
                self.assertEqual(self.path.read_bytes(), content)

    def test_browser_toolchain_mismatches_leave_measured_rates_unverified(self):
        for case in ("MX-FPS-03", "MX-FPS-04"):
            self.cases[case]["compatibility"]["build"] = {
                "trunk": "trunk 0.22.2", "web_pipeline_sha256": "0" * 64,
            }
            self.references[case]["compatibility"]["build"] = {
                "trunk": "trunk 0.21.14", "web_pipeline_sha256": "1" * 64,
            }
        content = self.save_reference()
        compared, passed = self.compare()
        self.assertFalse(passed)
        self.assertEqual([row["verdict"] for row in compared.values()],
                         ["passed", "passed", "unverified", "unverified"])
        for case in ("MX-FPS-03", "MX-FPS-04"):
            row = compared[case]
            self.assertEqual(row["verdict"], "unverified")
            self.assertEqual(row["median_fps"], 100)
            self.assertIsNone(row["change_percent"])
            self.assertEqual(row["reason"], "Reference settings are incompatible")
        self.assertEqual(self.path.read_bytes(), content)

    def test_old_schemas_are_incompatible_and_saved_measurements_can_be_compared_again(self):
        self.save_reference(schema=1)
        measured, passed = self.compare()
        self.assertFalse(passed)
        self.assertTrue(all(row["reason"] == "Reference schema is incompatible"
                            for row in measured.values()))
        with self.assertRaisesRegex(ValueError, "Result schema is incompatible"):
            compare_results({"schema": 1, "cases": measured}, self.path)

        content = self.save_reference()
        saved = {"schema": SCHEMA, "cases": measured, "passed": False}
        compared, passed = compare_results(saved, self.path)
        self.assertTrue(passed)
        for row in compared.values():
            self.assertEqual(row["change_percent"], 0)
            self.assertIsNone(row["reason"])
        self.assertEqual(compare_results({**saved, "cases": compared}, self.path), (compared, True))
        self.assertEqual(self.path.read_bytes(), content)

    def test_any_game_sample_at_the_cap_guard_fails_before_reference_comparison(self):
        self.cases["MX-FPS-01"] = running_case("MX-FPS-01", (190, 100, 10))
        self.cases["MX-FPS-02"] = running_case("MX-FPS-02", (120, 121, 190))
        self.cases["MX-FPS-04"] = running_case("MX-FPS-04", (120, 121, 189.99))
        for reference_available in (False, True):
            with self.subTest(reference_available=reference_available):
                if reference_available:
                    for key in GAME_CASES:
                        self.references[key]["reference_fps"] = 121
                    self.save_reference()
                rows, passed = self.compare()
                self.assertFalse(passed)
                guarded = rows["MX-FPS-02"]
                self.assertEqual(guarded["verdict"], "failed")
                self.assertEqual(guarded["median_fps"], 121)
                self.assertEqual(guarded["samples"][2]["fps"], 190)
                self.assertEqual(guarded["raw"][2]["sample"]["end_field"], 2900)
                self.assertIsNone(guarded["reference_fps"])
                self.assertIn("Warning: MX-FPS-02 sample 3 reached 190.000 FPS", guarded["reason"])
                self.assertIn("raising the application's playback speed limit", guarded["reason"])
                for key in ("MX-FPS-01", "MX-FPS-04"):
                    self.assertEqual(rows[key]["verdict"], "passed" if reference_available else "unverified")

        self.cases["MX-FPS-04"] = running_case("MX-FPS-04", (120, 121, 190.1))
        rows, passed = self.compare()
        self.assertFalse(passed)
        self.assertEqual(rows["MX-FPS-04"]["verdict"], "failed")
        self.assertIn("MX-FPS-04 sample 3 reached 190.100 FPS", rows["MX-FPS-04"]["reason"])

    def test_incomplete_game_case_retains_earlier_cap_warning_and_invalid_report(self):
        row = self.cases["MX-FPS-02"] = running_case("MX-FPS-02", (190,))
        invalid = {"error": "Game lost focus"}
        with self.assertRaisesRegex(RuntimeError, "Game lost focus") as failure:
            record_game_sample(row, invalid)
        row["error"] = str(failure.exception)
        self.cases["MX-FPS-04"] = running_case("MX-FPS-04", (100,))
        self.save_reference()
        rows, passed = self.compare()
        self.assertFalse(passed)
        for key in GAME_CASES:
            self.assertEqual(rows[key]["verdict"], "failed")
            self.assertIsNone(rows[key]["median_fps"])
        self.assertIn("MX-FPS-02 sample 1 reached 190.000 FPS", rows["MX-FPS-02"]["reason"])
        self.assertEqual(rows["MX-FPS-02"]["error"], "Game lost focus")
        self.assertEqual(rows["MX-FPS-02"]["raw"][1], invalid)
        self.assertEqual(rows["MX-FPS-04"]["reason"], "No complete measurement")

    def test_three_valid_samples_and_matching_clock_count_are_required(self):
        with self.assertRaisesRegex(ValueError, "complete samples"):
            validate_samples([{"count": 120, "seconds": 1.0}])
        with self.assertRaisesRegex(ValueError, "Invalid sample"):
            validate_samples([{"count": 120, "seconds": 0.0}] * 3)
        work = {"emulated_ccks_per_series": 500, "guest_before": {"fields": 32},
                "guest_after": {"fields": 152}, "width": 320, "height": 256, "pc": 4096}
        verify_matching_work(work, work.copy())
        with self.assertRaisesRegex(ValueError, "emulated_ccks_per_series"):
            verify_matching_work(work, {**work, "emulated_ccks_per_series": 501})


    def test_game_media_identity_records_boot_mode_and_adf_digest(self):
        disk = self.path.with_name("scene.adf")
        disk_bytes = b"original disk fixture"
        disk.write_bytes(disk_bytes)

        with patch.object(fps, "ADF", disk):
            media = game_media_identity()
            self.assertEqual(media, {
                "boot_mode": "manual-setup-df0",
                "adf_sha256": hashlib.sha256(disk_bytes).hexdigest(),
            })
            disk.write_bytes(b"changed disk fixture")
            self.assertNotEqual(game_media_identity()["adf_sha256"], media["adf_sha256"])

    def test_historical_game_refresh_and_rom_digest_are_ignored_for_comparison(self):
        approved_bytes = fps.REFERENCE.read_bytes()
        approved = json.loads(approved_bytes)
        self.assertEqual(approved["schema"], 2)
        self.references = approved["cases"]
        for key in GAME_CASES:
            compatibility = self.references[key]["compatibility"]
            compatibility["workload"]["rom_sha256"] = hashlib.sha256(b"historical ROM fixture").hexdigest()
            compatibility["display"]["display_refresh_hz"] = 120
        for key, reference in self.references.items():
            rate = reference["reference_fps"]
            row = running_case(key, (rate, rate, rate))
            row["compatibility"] = deepcopy(reference["compatibility"])
            if key in GAME_CASES:
                del row["compatibility"]["workload"]["rom_sha256"]
                del row["compatibility"]["display"]["display_refresh_hz"]
            self.cases[key] = row

        historical_bytes = self.save_reference()
        original_reference = deepcopy(self.references)
        rows, passed = self.compare()
        self.assertTrue(passed)
        self.assertNotIn("rom_sha256", json.dumps(rows))
        self.assertNotIn("display_refresh_hz", json.dumps(rows))
        with patch.object(fps, "load_reference", return_value=(self.references, None)):
            self.assertEqual(self.compare(), (rows, True))
            self.assertEqual(self.compare(), (rows, True))
        self.assertEqual(self.references, original_reference)
        self.assertEqual(self.path.read_bytes(), historical_bytes)
        self.assertEqual(fps.REFERENCE.read_bytes(), approved_bytes)

        for key in GAME_CASES:
            del self.references[key]["compatibility"]["workload"]["rom_sha256"]
            del self.references[key]["compatibility"]["display"]["display_refresh_hz"]
        self.save_reference()
        self.assertEqual(self.compare(), (rows, True))

        # An earlier report can be compared again even if its refresh rate
        # differs from the reference or the reference no longer has one.
        for key in GAME_CASES:
            self.cases[key]["compatibility"]["display"]["display_refresh_hz"] = 60
        for references in (self.references, original_reference):
            self.references = references
            self.save_reference()
            compared, passed = self.compare()
            self.assertTrue(passed)
            for key in GAME_CASES:
                self.assertEqual(compared[key]["change_percent"], rows[key]["change_percent"])
        for key in GAME_CASES:
            del self.cases[key]["compatibility"]["display"]["display_refresh_hz"]

        for key, path, update in (
            ("MX-FPS-02", ("workload", "adf_sha256"), "different ADF"),
            ("MX-FPS-04", ("workload", "boot_mode"), "raw-program"),
            ("MX-FPS-02", ("workload", "sha256"), "different program"),
            ("MX-FPS-04", ("sampling", "speed"), 2),
            ("MX-FPS-02", ("display", "renderer"), "different renderer"),
            ("MX-FPS-04", ("display", "viewport_points"), [160, 120]),
            ("MX-FPS-02", ("display", "pixels_per_point"), 1.75),
            ("MX-FPS-04", ("display_refresh_hz",), 60),
            ("MX-FPS-03", ("display",), {"display_refresh_hz": 60}),
            ("MX-FPS-02", ("rom_sha256",), "digest at the wrong level"),
            ("MX-FPS-03", ("workload", "rom_sha256"), "digest in an uncapped case"),
        ):
            with self.subTest(key=key, path=path):
                self.references = deepcopy(original_reference)
                compatibility = self.references[key]["compatibility"]
                target = compatibility[path[0]] if len(path) == 2 else compatibility
                target[path[-1]] = update
                content = self.save_reference()
                compared, passed = self.compare()
                self.assertFalse(passed)
                self.assertEqual(compared[key]["verdict"], "unverified")
                self.assertEqual(compared[key]["reason"], "Reference settings are incompatible")
                self.assertIsNone(compared[key]["change_percent"])
                self.assertTrue(all(row["verdict"] == "passed" for case, row in compared.items() if case != key))
                self.assertEqual(self.path.read_bytes(), content)

    def test_game_sessions_require_matching_renderer_and_scales(self):
        for field, updated in (("renderer", "another renderer"), ("screen_scale", "One"),
                               ("pixels_per_point", 2.0)):
            with self.subTest(field=field):
                row = {"compatibility": {}}
                record_game_sample(row, game_run())
                changed = game_run()
                dest = changed if field == "renderer" else changed["display"]
                dest[field] = updated
                with self.assertRaisesRegex(ValueError, "Game display settings differed between sessions"):
                    record_game_sample(row, changed)

    def test_missing_adf_keeps_game_rows_unverified_without_building(self):
        disk = self.path.with_name("missing-scene.adf")
        with patch.object(fps, "ADF", disk), patch.object(fps, "build_settings") as build:
            for key in GAME_CASES:
                row = self.cases[key] = {}
                measure(row, key, self.path.parent, None, {})
                self.assertEqual(row["missing_input"], "The checked-in Mixed Load FPS ADF is unavailable.")
        build.assert_not_called()
        self.save_reference()
        rows, passed = self.compare()
        self.assertFalse(passed)
        self.assertEqual([row["verdict"] for row in rows.values()],
                         ["passed", "unverified", "passed", "unverified"])
        self.assertIsNone(rows["MX-FPS-02"]["median_fps"])
        self.assertIsNone(rows["MX-FPS-04"]["median_fps"])

    def test_game_requires_advancing_boot_and_final_observations(self):
        report = game_run()
        first, confirmed, final = (report[key] for key in ("boot_first", "guest_before", "guest_after"))
        with self.assertRaisesRegex(ValueError, "Incomplete Game boot"):
            game_sample({**report, "boot_first": None})
        for key in ("cck", "field_number", "fields", "work_loops"):
            with self.subTest(stage="boot", key=key):
                with self.assertRaisesRegex(ValueError, "counters failed to advance"):
                    game_sample({**report, "guest_before": {**confirmed, key: first[key]}})
            with self.subTest(stage="final", key=key):
                with self.assertRaisesRegex(ValueError, "counters failed to advance"):
                    game_sample({**report, "guest_after": {**final, key: confirmed[key]}})
        with self.assertRaisesRegex(ValueError, "guest fault"):
            game_sample({**report, "boot_first": {**first, "fault": 1}})
        with self.assertRaisesRegex(RuntimeError, "Guest boot timed out"):
            game_sample({**report, "error": "Guest boot timed out"})

    def test_game_counts_all_fields_over_the_actual_elapsed_time(self):
        report = game_run()
        sample = game_sample(report)
        self.assertEqual(sample, {
            "warmup_start_field": 968, "start_field": 1000, "end_field": 1120,
            "count": 120, "seconds": 10.5, "speed": 4.0, "fps": 120 / 10.5,
        })
        stalled = game_sample(game_run(count=0, seconds=10))
        self.assertEqual(stalled["fps"], 0)

    def test_game_rejects_legacy_counts_and_invalid_timing_boundaries(self):
        report = game_run()
        for update, reason in (
            ({"start_field": None}, "boundary counts"),
            ({"end_field": 1 << 64}, "boundary counts"),
            ({"warmup_start_field": 967}, "outside guest observations"),
            ({"warmup_start_field": 969}, "32 completed Game fields"),
            ({"end_field": 999}, "boundaries regressed"),
            ({"end_field": 1131}, "outside guest observations"),
            ({"seconds": 9.999}, "at least 10 seconds"),
            ({"seconds": float("inf")}, "at least 10 seconds"),
            ({"speed": 2}, "at 4x speed"),
        ):
            with self.subTest(update=update), self.assertRaisesRegex(ValueError, reason):
                game_sample({**report, "sample": {**report["sample"], **update}})
        with self.assertRaisesRegex(ValueError, "boundary counts"):
            game_sample({**report, "sample": {
                "submissions": 498, "seconds": 10, "deadline_delay_seconds": 0.0003,
            }})


    def run_public_fps(self, settings, *options, root=None, group="all"):
        root = root if root is not None else self.path.parent

        def launch(command, *, env, **_):
            # Run through the public verifier and its real output filter. Use
            # the same worker route in-process to supply repeatable measurements.
            self.assertEqual(command[1:3], ["tools/verify/verify.py", "--_mixed-load-fps"])
            self.assertTrue(all(secret not in command for secret in settings.values()))
            with patch.dict(os.environ, env, clear=True), contextlib.redirect_stdout(io.StringIO()) as child:
                code = verify.main(command[2:])
            process = MagicMock()
            process.__enter__.return_value = process
            process.stdout = child.getvalue().splitlines(keepends=True)
            process.wait.return_value = code
            return process

        with (
            patch.dict(os.environ, settings, clear=True),
            patch.object(verify, "REPO_ROOT", root),
            patch("execution.REPO_ROOT", root),
            patch.object(fps, "REPO_ROOT", root),
            patch.object(fps, "TEMP_ROOT", root / ".agent/tmp/mixed-load-fps"),
            patch.object(fps, "REFERENCE", self.path),
            patch.object(fps, "source_identity", return_value={"revision": "fixture"}),
            patch("timing_report.git", return_value=b"fixture"),
            patch.object(verify, "run_reported", side_effect=lambda _name, _argv, run, **_: run(None)),
            patch("execution.subprocess.Popen", side_effect=launch) as process,
            contextlib.redirect_stdout(io.StringIO()) as output,
        ):
            code = verify.main(["test", "fps", "mixed_load_fps", group, *options])
        process.assert_called_once()
        return code, output.getvalue()

    def test_public_verdict_uses_current_evidence_and_shows_each_case(self):
        self.save_reference()
        results = self.path.with_name("reports")
        report = results / "mixed-load-fps/result.json"
        rom = supply_rom(self.path.parent)
        browser = self.path.with_name("private browser.exe").resolve()
        settings = {"AMIGA_FPS_BROWSER_EXECUTABLE": str(browser),
                    "AMIGA_FPS_NATIVE_REFRESH_HZ": "invalid"}

        def fixture(row, case, directory, runtime, native):
            self.assertEqual(runtime.kickstart_rom, rom)
            self.assertEqual(runtime.kickstart_bytes, MATCHING_ROM)
            self.assertEqual(runtime.browser_executable, browser)
            row.update(deepcopy(self.cases[case]))

        normal = self.cases["MX-FPS-02"]
        for evidence, expected, reason in (
            (normal, "passed", None),
            (running_case("MX-FPS-02", (190, 120, 121)), "failed", "MX-FPS-02 sample 1 reached 190.000 FPS"),
            ({**normal, "compatibility": {"sampling": {"metric": "old"}}},
             "unverified", "Reference settings are incompatible"),
        ):
            with self.subTest(expected=expected, reason=reason):
                self.cases["MX-FPS-02"] = evidence
                with patch.object(fps, "measure", side_effect=fixture) as measured:
                    code, console = self.run_public_fps(settings, "--results-dir", str(results))
                self.assertEqual([call.args[1] for call in measured.call_args_list], list(CASES))
                content = report.read_text(encoding="utf-8")
                result = json.loads(content)
                self.assertEqual(result["schema"], 2)
                self.assertEqual(list(result["cases"]), list(CASES))
                row = result["cases"]["MX-FPS-02"]
                self.assertEqual(row["verdict"], expected)
                if reason is not None:
                    self.assertIn(reason, row["reason"])
                self.assertEqual(result["passed"], expected == "passed")
                self.assertEqual(code, int(not result["passed"]))
                self.assertIn(f"[INFO] Mixed Load FPS report: {report}", console)
                self.assertNotIn(str(rom), console + content)
                self.assertNotIn(str(browser), console + content)
                for name in ("display_refresh_hz", "raf_median_ms", "AMIGA_FPS_NATIVE_REFRESH_HZ"):
                    self.assertNotIn(name, content + console)
                self.assertTrue(any((results / "verify").glob("*.log")))
                for key, row in result["cases"].items():
                    self.assertRegex(console, rf"(?m)^\[INFO\] {key} .* {row['verdict']}$")
                if expected == "failed":
                    self.assertIn("[WARN] Warning: MX-FPS-02 sample 1 reached 190.000 FPS", console)

    def test_public_fps_rejects_invalid_rom_before_building_or_measuring(self):
        decoy = self.path.with_name("valid decoy.rom")
        decoy.write_bytes(bytes(ROM_BYTES))
        for input_kind, contents, reason in (
            ("missing", None, "The file is missing or unreadable"),
            ("directory", None, "The file is missing or unreadable"),
            ("too small", bytes(262143), "Found 262143 bytes"),
            ("too large", bytes(262145), "Found 262145 bytes"),
            ("wrong checksum", ALTERED_ROM, "SHA-256 checksum failed"),
        ):
            with (
                self.subTest(input_kind=input_kind),
                tempfile.TemporaryDirectory(dir=self.path.parent) as checkout,
                patch.object(fps, "run_measurement") as run,
                patch.object(fps, "command") as build,
                patch.object(execution, "chromium") as browser,
                patch.object(fps, "measure") as measured,
            ):
                root = Path(checkout).resolve()
                self.assertNotEqual(Path.cwd(), root)
                write_manifest(root)
                rom = root / ROM_PATH
                if input_kind == "directory":
                    rom.mkdir(parents=True)
                elif contents is not None:
                    rom.write_bytes(contents)
                code, console = self.run_public_fps({"AMIGA_FPS_KICKSTART_ROM": str(decoy)}, root=root)
                self.assertEqual(code, 1)
                self.assertIn("tests/kickstarts/kickstart-1.3.rom", console)
                self.assertIn("262144-byte Kickstart 1.3 ROM", console)
                self.assertIn("tests/kickstarts/manifest.json", console)
                self.assertIn(reason, console)
                self.assertNotIn(str(rom), console)
                self.assertNotIn(str(decoy), console)
                self.assertFalse((root / ".agent/tmp/mixed-load-fps/result.json").exists())
                run.assert_not_called()
                build.assert_not_called()
                browser.assert_not_called()
                measured.assert_not_called()

    def test_public_scoped_reports_share_a_directory_and_engine_needs_no_rom(self):
        self.save_reference()
        results = self.path.with_name("reports")
        directory = results / "mixed-load-fps"
        directory.mkdir(parents=True)
        all_report = directory / "result.json"
        all_report.write_text("Earlier all-case report", encoding="utf-8")
        rom = self.path.parent / ROM_PATH

        def fixture(row, case, _directory, runtime, _native):
            contents = MATCHING_ROM if case in GAME_CASES else None
            self.assertEqual(runtime.kickstart_bytes, contents)
            row.update(deepcopy(self.cases[case]))

        def run_profile(profile, scope, keys):
            _, args = parse_args([profile])
            commands = [command for _, phase in select_phases(args, results_dir=results)
                        for _, command, _ in phase if command[2:3] == ["--_mixed-load-fps"]]
            self.assertEqual([command[2:] for command in commands], [["--_mixed-load-fps", scope, str(results)]])
            with patch.object(fps, "measure", side_effect=fixture) as measured:
                code, console = self.run_public_fps({}, "--results-dir", str(results), group=scope)
            self.assertEqual(code, 0, console)
            self.assertEqual([call.args[1] for call in measured.call_args_list], keys)
            report = directory / f"{scope}.json"
            self.assertIn(f"[INFO] Mixed Load FPS report: {report}", console)
            result = json.loads(report.read_text(encoding="utf-8"))
            self.assertEqual(result["scope"], scope)
            self.assertEqual(list(result["cases"]), keys)
            self.assertTrue(result["passed"])
            return report.read_bytes()

        self.assertFalse(rom.exists())
        engine = run_profile("commit", "engine", ["MX-FPS-01", "MX-FPS-03"])
        supply_rom(self.path.parent)
        run_profile("milestone", "game", ["MX-FPS-02", "MX-FPS-04"])
        self.assertEqual((directory / "engine.json").read_bytes(), engine)
        self.assertEqual(all_report.read_text(encoding="utf-8"), "Earlier all-case report")

    def test_public_runtime_settings_default_output_and_private_diagnostics(self):
        self.save_reference()
        root = self.path.parent
        report = root / ".agent/tmp/mixed-load-fps/result.json"
        rom = supply_rom(self.path.parent)
        browser = root / "private browser.exe"
        supplied = {"AMIGA_FPS_BROWSER_EXECUTABLE": str(browser)}

        def fixture(row, case, directory, runtime, _native):
            row.update(deepcopy(self.cases[case]))
            if case == "MX-FPS-02":
                staged = directory / ROM_PATH.name
                row["raw"][0]["error"] = f"Cannot open {runtime.kickstart_rom} or {staged}"
            if case == "MX-FPS-04":
                raise RuntimeError(f"Cannot start {runtime.browser_executable.as_posix()}")

        with patch.object(fps, "measure", side_effect=fixture):
            code, console = self.run_public_fps(supplied)
        self.assertEqual(code, 1)
        self.assertIn(f"[INFO] Mixed Load FPS report: {report}", console)
        content = report.read_text(encoding="utf-8")
        result = json.loads(content)
        self.assertEqual(result["cases"]["MX-FPS-02"]["raw"][0]["error"],
                         "Cannot open [private path] or [private path]")
        self.assertEqual(result["cases"]["MX-FPS-04"]["reason"], "RuntimeError: Cannot start [private path]")
        for path in (rom, browser):
            self.assertNotIn(str(path), content + console)
            self.assertNotIn(path.as_posix(), content + console)


    def test_report_cannot_overwrite_private_rom(self):
        rom = supply_rom(self.path.parent)
        with (
            patch.dict(os.environ, {}, clear=True),
            patch.object(fps, "REPO_ROOT", self.path.parent),
            patch.object(fps, "measure") as measured,
        ):
            settings = fps.load_settings()
            with self.assertRaisesRegex(ValueError, "The report path must differ from the workload and boot media paths"):
                fps.run_measurement(rom, settings)
        measured.assert_not_called()
        self.assertEqual(rom.read_bytes(), MATCHING_ROM)

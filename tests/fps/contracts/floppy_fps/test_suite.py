"""Check Floppy FPS workload routing and field, drive and disk observations."""

from copy import deepcopy
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from contracts.fixtures import SOURCE, browser_build_artifact, case, native_build_artifact, prepared_with, write_browser_build
from fps import execution, field_trace, observations, peak, reference, selection
from fps.floppy_fps import suite

from .fixtures import FLOPPY_CASES, PRISTINE, case_observations


class FloppyFpsTests(unittest.TestCase):
    def test_every_registered_case_checks_its_own_reference(self):
        for case_id, platform, group, workload in FLOPPY_CASES:
            item = case(case_id)
            raw = case_observations(case_id, 100)
            pristine = PRISTINE if workload == "write" or platform == "browser" and group == "game" else None
            value, runtime = observations.validate(item, raw, pristine)
            self.assertEqual(value["fps"], 100)
            self.assertNotIn("geometry", raw)
            features = [execution.GAME_FEATURE] if group == "game" else []
            artifact = (browser_build_artifact(features=features) if platform == "browser"
                        else native_build_artifact(features=features)[1])
            build = {"profile": "release", "features": features}
            inputs = {"protocol": field_trace.PROTOCOL, "build": build, "artifact": artifact,
                      "workload": workload, "platform": item.platform}
            approval = {"approved": True, "approval": "fixture approval", "fps": 100, "unit": "fields/s",
                        "tolerance": 0.05, "inputs": reference.compatibility(inputs), "runtime": runtime}
            for measured, verdict in ((95, "passed"), (105, "passed"), (94.99, "failed"), (105.01, "failed")):
                with self.subTest(case=case_id, rate=measured):
                    row = {"inputs": inputs, "runtime": runtime, "peak": {"fps": measured}}
                    reference.compare(case_id, row, approval, "fixture digest")
                    self.assertEqual(row["verdict"], verdict)
                    self.assertEqual(row["reference"]["fps"], 100)
            for change, reason in (
                ({"platform": "wrong"}, "lacks FPS release build settings"),
                ({"workload": "other"}, "incompatible"),
                ({"protocol": {}}, "incompatible"),
                ({"build": {**build, "profile": "debug"}}, "lacks FPS release build settings"),
                ({"build": {**build, "features": ["obsolete-feature"]}}, "features differ"),
            ):
                with self.subTest(case=case_id, change=change):
                    row = {"inputs": inputs | change, "runtime": runtime, "peak": value}
                    reference.compare(case_id, row, approval, "fixture digest")
                    self.assertEqual(row["verdict"], "unverified")
                    self.assertIn(reason, row["reason"])

    def test_rejects_incomplete_or_stalled_observations(self):
        item = case("FL-FPS-01")
        original = case_observations(item.id, 100)
        bad = deepcopy(original)
        del bad["sample"]
        with self.assertRaises(KeyError):
            observations.validate(item, bad)
        for previous, current in (("start", "midpoint"), ("midpoint", "end")):
            with self.subTest(boundary=current):
                bad = deepcopy(original)
                bad["sample"][current]["guest"]["fault"] = 1
                with self.assertRaisesRegex(ValueError, "recorded a fault"):
                    observations.validate(item, bad)
                bad["sample"][current]["guest"]["fault"] = 0
                bad["sample"][current]["guest"]["transfers"] = bad["sample"][previous]["guest"]["transfers"]
                with self.assertRaisesRegex(ValueError, "did not advance in both halves"):
                    observations.validate(item, bad)
        bad = deepcopy(original)
        bad["sample"]["midpoint_seconds"] = 12.35
        with self.assertRaisesRegex(ValueError, "timely"):
            observations.validate(item, bad)

    def test_game_requires_verified_window_mode_scene_and_rates_below_cap(self):
        item = case("FL-FPS-02")
        raw = case_observations(item.id, 100)
        launch_mode = execution.NATIVE_GAME_LAUNCH_MODE
        self.assertEqual(observations.validate(item, raw, launch_mode=launch_mode)[0]["fps"], 100.0)
        with self.assertRaisesRegex(ValueError, "playback limit"):
            observations.validate(item, case_observations(item.id, 190))
        for change in ({"window_mode": "fullscreen"}, {"scene_field": 0}, {"workload": "wrong"}):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError, "window mode, workload and scene"):
                observations.validate(item, raw | change, launch_mode=launch_mode)
        historic = {key: value for key, value in raw.items() if key != "window_mode"} | {"fullscreen": True}
        self.assertEqual(observations.validate(item, historic, launch_mode="native-fullscreen")[0]["fps"], 100.0)
        with self.assertRaisesRegex(ValueError, "window mode"):
            observations.validate(item, historic, launch_mode=launch_mode)

    def test_engine_write_uses_the_entire_disk_and_matches_recordings(self):
        item = case("FL-FPS-05")
        raw = case_observations(item.id, 100)
        self.assertEqual(observations.validate(item, raw, PRISTINE)[0]["fps"], 100.0)
        for key, value, reason in (
            ("completed_gates", 44, "Closed recordings"),
            ("guest_transfers", 45, "Closed recordings"),
            ("scratch_matches", False, "scratch sector"),
            ("output_adf", {**raw["writeback"]["output_adf"], "bytes": len(PRISTINE) + 1}, "image length"),
            ("output_adf", {**raw["writeback"]["output_adf"], "scratch_sha256": "wrong"}, "all 512"),
            ("output_adf", {**raw["writeback"]["output_adf"], "suffix_sha256": "wrong"}, "outside"),
        ):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, reason):
                observations.validate(item, {**raw, "writeback": {**raw["writeback"], key: value}}, PRISTINE)

    def test_idle_samples_reject_invalid_drive_state_at_each_boundary(self):
        for case_id, field, invalid in (
            ("FL-FPS-09", "angle_end", 51),
            ("FL-FPS-10", "motor_on", True),
            ("FL-FPS-11", "ready", False),
            ("FL-FPS-11", "disk_dma_disabled", False),
            ("FL-FPS-12", "angle_end", 50),
            ("FL-FPS-13", "inserted", True),
            ("FL-FPS-13", "index_high", False),
            ("FL-FPS-14", "data_high", False),
        ):
            for boundary in ("state_at_start", "state_at_end"):
                with self.subTest(case=case_id, boundary=boundary, field=field):
                    raw = case_observations(case_id, 100)
                    raw[boundary][field] = invalid
                    with self.assertRaisesRegex(ValueError, f"Incorrect DF0 state at {boundary}"):
                        observations.validate(case(case_id), raw)

    def test_every_case_uses_the_correct_fixture_and_platform_preparation(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        native_engine = directory / "engine"
        native_game = directory / "game"
        native_engine.write_bytes(b"engine")
        native_game.write_bytes(b"game")
        dist = directory / "web"
        dist.mkdir()
        (dist / "module.wasm").write_bytes(b"wasm")
        write_browser_build(dist)
        cases = selection.FLOPPY_FPS_CASES
        with (patch.object(peak, "source_identity", return_value=SOURCE),
              patch.object(execution, "read_kickstart", return_value=b"fixture Kickstart"),
              patch.object(execution, "optional_path", return_value=None),
              patch.object(execution, "build_settings", return_value={"profile": "release"}),
              patch.object(suite, "wasm_build_settings", return_value={"target": "wasm32"}),
              patch.object(peak, "game_desktop"),
              patch.object(peak, "browser_preflight",
                           side_effect=lambda _, *, headless, **__: {"headless": headless}),
              patch.object(peak.floppy_native_engine, "build_example",
                           return_value=native_build_artifact(native_engine)) as build_engine,
              patch.object(execution, "build_game", return_value=native_build_artifact(native_game)) as build_game,
              patch.object(execution, "build_browser_game", return_value=dist) as build_package,
              patch.object(execution.Artifacts, "web", return_value=(dist, "hash")) as build_web):
            prepared = peak.prepare(directory / "run", cases, calibration=True)
        self.assertEqual(prepared.setup_errors, {})
        build_engine.assert_called_once_with(training=None)
        build_game.assert_called_once_with(training=None)
        self.assertEqual({call.args[0] for call in build_web.call_args_list}, {execution.WEB_FLOPPY})
        self.assertEqual([call.args[:3] for call in build_package.call_args_list], [
            (directory / "run" / "FL-FPS-04", "FL-FPS-04", suite.FIXTURES / "read.adf"),
            (directory / "run" / "FL-FPS-08", "FL-FPS-08", suite.FIXTURES / "write.adf"),
        ])
        self.assertTrue(all(call.kwargs == {"writable": True} for call in build_package.call_args_list))
        for case_id, platform, group, workload in FLOPPY_CASES:
            with self.subTest(case=case_id):
                item = case(case_id)
                setup = prepared.setups[item]
                self.assertEqual(setup.inputs["platform"], platform)
                self.assertEqual(setup.inputs["protocol"], field_trace.PROTOCOL)
                self.assertEqual(setup.inputs["workload"]["program_sha256"],
                                 execution.sha256(suite.FIXTURES / f"{workload}.bin"))
                self.assertEqual(setup.adf.name, "write.adf" if workload == "write" else "read.adf")
                if group == "game" and platform == "native":
                    self.assertIsNotNone(setup.disposable)
                    self.assertNotEqual(setup.disposable, setup.adf)
                    self.assertEqual(setup.disposable.read_bytes(), setup.adf.read_bytes())
                else:
                    self.assertIsNone(setup.disposable)
                if group == "game":
                    self.assertEqual(setup.inputs["sampling"]["speed"], 4.0)
                if platform == "browser":
                    self.assertEqual(setup.artifact, dist)
                    expected = {"headless": group == "engine"}
                    if group == "game":
                        expected.update(viewport=execution.FLOPPY_VIEWPORT,
                                        device_scale_factor=execution.FLOPPY_DEVICE_SCALE)
                    self.assertEqual(setup.inputs["browser"], expected)
                else:
                    self.assertEqual(setup.artifact, native_game if group == "game" else native_engine)

    def test_native_floppy_game_compares_library_peak_and_rejects_manual_reference(self):
        temporary = Path(self.enterContext(tempfile.TemporaryDirectory()))
        cases = {
            case("FL-FPS-02"): (120.83119881525509, 121),
            case("FL-FPS-06"): (119.77146406940916, 120),
        }
        records, digest = reference.load(peak.REFERENCE_PATHS[selection.FLOPPY_FPS])
        prepared = prepared_with(cases, temporary, references=records)
        prepared.reference_digests[selection.FLOPPY_FPS] = digest
        for item, (approved_fps, fixture_fps) in cases.items():
            record = records[item.id]
            inputs = deepcopy(record["inputs"])
            inputs.pop("pgo", None)
            inputs["artifact"] = native_build_artifact(features=(execution.GAME_FEATURE,))[1]
            record = {**record, "inputs": reference.compatibility(inputs)}
            self.assertEqual(inputs["workload"]["boot_mode"], execution.NATIVE_LIBRARY_BOOT_MODE)
            self.assertEqual(inputs["launch_mode"], execution.NATIVE_GAME_LAUNCH_MODE)
            self.assertEqual(record["fps"], approved_fps)
            self.assertEqual(record["tolerance"], 0.05)
            adf = temporary / f"{item.id}.adf"
            adf.write_bytes(PRISTINE)
            prepared.setups[item] = peak.CaseSetup(temporary / "fixture.exe", adf, None, inputs)
            raw = case_observations(item.id, fixture_fps) | deepcopy(record["runtime"])

            manual = deepcopy(record)
            manual["inputs"]["workload"]["boot_mode"] = "manual-setup-df0"
            for approved, verdict in ((record, "passed"), (manual, "unverified")):
                boot_mode = approved["inputs"]["workload"]["boot_mode"]
                with (self.subTest(case=item.id, boot_mode=boot_mode), patch.object(prepared, "verify_inputs"),
                      patch.object(prepared, "native_measurement", return_value=raw) as measure,
                      patch.dict(prepared.references, {item.id: approved})):
                    row = prepared.run_case(item)
                    measure.assert_called_once()
                    self.assertEqual(row["verdict"], verdict, row["reason"])
                    if verdict == "unverified":
                        self.assertIn("inputs are incompatible", row["reason"])
                    self.assertAlmostEqual(row["peak"]["fps"], fixture_fps, places=5)
                    self.assertEqual(row["runtime"], record["runtime"])
                    self.assertEqual(row["reference"], approved | {"file_sha256": digest})

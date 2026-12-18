"""Check Mixed Load FPS compatibility, boot requirements and runtime evidence."""

from copy import deepcopy
from functools import partial
import os
from pathlib import Path
import sys
import tempfile
import tomllib
import unittest
from unittest.mock import patch

from kickstarts.rom_checksum_fixture import ALTERED_ROM, MATCHING_ROM, write_manifest

from contracts.fixtures import (
    SOURCE, browser_build_artifact, case, mixed_engine, mixed_game, native_build_artifact, prepared_with,
    write_browser_build,
)
from fps import execution, field_trace, observations, peak, reference, selection
from fps.mixed_load_fps import suite

from .fixtures import supply_rom


def manual_boot_reference(record, inputs):
    manual_inputs = deepcopy(reference.compatibility(inputs))
    manual_inputs["workload"]["boot_mode"] = "manual-setup-df0"
    return {**record, "inputs": manual_inputs}


class MixedLoadFpsTests(unittest.TestCase):
    def test_native_game_uses_tracked_adf_and_rejects_a_manual_reference(self):
        item = case("MX-FPS-02")
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        rom = supply_rom(directory)
        setup = execution.Settings(rom, None, MATCHING_ROM)
        records, _ = reference.load(peak.REFERENCE_PATHS[selection.MIXED_LOAD_FPS])
        record = records[item.id]
        adf, workload, sampling = peak.case_workload(item, setup)
        self.assertEqual(adf, suite.ADF)
        self.assertEqual(adf.name, "mixed_load_fps.adf")
        self.assertEqual(workload["adf_sha256"], execution.sha256(adf))
        self.assertEqual(workload["program_sha256"], execution.sha256(suite.PROGRAM))
        self.assertEqual(workload["rom_sha256"], execution.sha256(rom))
        self.assertEqual(workload["boot_mode"], execution.NATIVE_LIBRARY_BOOT_MODE)
        self.assertEqual(sampling, {"warmup_fields": 32, "speed": 4.0})
        self.assertEqual(record["inputs"]["workload"]["boot_mode"], "library-start-df0")

        inputs = {**record["inputs"], "workload": workload}
        inputs.pop("pgo", None)
        inputs["artifact"] = native_build_artifact(features=(execution.GAME_FEATURE,))[1]
        manual_record = manual_boot_reference(record, inputs)
        prepared = prepared_with((item,), directory, references={item.id: manual_record})
        prepared.setups[item] = peak.CaseSetup(directory / "candidate.exe", adf, None, inputs)
        raw = {**mixed_game(100), "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE}
        with (patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", return_value=raw) as measure):
            row = prepared.run_case(item)
        measure.assert_called_once()
        self.assertEqual(row["verdict"], "unverified", row["reason"])
        self.assertIn("inputs are incompatible", row["reason"])
        self.assertEqual(row["peak"], field_trace.peak(raw["field_boundaries_ns"]))
        self.assertEqual(row["reference"], {
            **manual_record, "file_sha256": prepared.reference_digests[item.suite],
        })

    def test_invalid_or_missing_firmware_blocks_game_before_build_or_measurement(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        write_manifest(root)
        game, engine = case("MX-FPS-02"), case("MX-FPS-01")
        fixture = root / "engine.exe"
        fixture.write_bytes(b"fixture executable")
        for index, content in enumerate((None, b"wrong size", ALTERED_ROM)):
            rom = root / execution.KICKSTART_PATH
            if content is not None:
                rom.write_bytes(content)
            with (self.subTest(index=index), patch.object(peak, "REPO_ROOT", root),
                  patch.object(peak, "source_identity", return_value=SOURCE),
                  patch.object(execution, "build_settings", return_value={"profile": "release"}),
                  patch.object(execution, "build_game") as game_build,
                  patch.object(peak.mixed_native_engine, "build_example",
                               return_value=native_build_artifact(fixture)) as engine_build):
                prepared = peak.prepare(root / f"result-{index}", (game, engine), calibration=True)
                with patch.object(prepared, "native_measurement") as measure:
                    result = prepared.run_case(game)
                    measure.assert_not_called()
            self.assertEqual(result["verdict"], "unverified")
            self.assertIn("readable 262144-byte Kickstart 1.3 ROM", result["reason"])
            failure = ("missing or unreadable", "Size check failed", "SHA-256 checksum failed")[index]
            self.assertIn(failure, result["reason"])
            self.assertIsNone(result["inputs"])
            self.assertIsNone(result["peak"])
            self.assertIn(engine, prepared.setups)
            engine_build.assert_called_once_with(training=None)
            game_build.assert_not_called()

    def test_browser_package_reports_a_peak_and_rejects_a_manual_reference(self):
        item = case("MX-FPS-04")
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        rom = supply_rom(directory)
        settings = execution.Settings(rom, None, MATCHING_ROM)
        records, _ = reference.load(peak.REFERENCE_PATHS[item.suite])
        record = records[item.id]
        self.assertEqual(record["inputs"]["workload"]["boot_mode"], "package-start-df0")
        adf, workload, _ = peak.case_workload(item, settings)
        self.assertEqual(workload["boot_mode"], execution.BROWSER_PACKAGE_BOOT_MODE)
        inputs = {**record["inputs"], "workload": workload,
                  "artifact": browser_build_artifact(features=(execution.GAME_FEATURE,))}
        manual_record = manual_boot_reference(record, inputs)
        prepared = prepared_with((item,), directory, references={item.id: manual_record})
        prepared.setups[item] = peak.CaseSetup(directory / "dist", adf, None, inputs)
        raw = {
            **mixed_game(100), "boot_mode": "package-start-df0",
            "browser_version": inputs["browser"]["version"], "browser_device_scale_factor": 1,
            "package_boot": {
                "game_id": "mx-fps-04", "disk_id": execution.BROWSER_DF0_ID, "previous_generation": 1,
                "rom_sha256": execution.sha256(rom), "base_adf_sha256": execution.sha256(adf),
                "storage_route": "indexeddb", "write_access": False,
            },
        }
        with (patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "browser_measurement", return_value=raw) as measure):
            row = prepared.run_case(item)
        measure.assert_called_once()
        self.assertEqual(row["verdict"], "unverified", row["reason"])
        self.assertIn("inputs are incompatible", row["reason"])
        self.assertEqual(row["peak"], field_trace.peak(raw["field_boundaries_ns"]))
        self.assertEqual(row["reference"], {
            **manual_record, "file_sha256": prepared.reference_digests[item.suite],
        })

    def test_boot_and_final_game_counters_must_advance(self):
        raw = mixed_game(100)
        item = case("MX-FPS-04")
        first, confirmed, after = (raw[name] for name in ("boot_first", "guest_before", "guest_after"))
        for key in ("cck", "field_number", "fields", "work_loops"):
            with self.subTest(key=key):
                for name, current, previous in (("guest_before", confirmed, first), ("guest_after", after, confirmed)):
                    with self.assertRaisesRegex(ValueError, "counters failed to advance"):
                        observations.validate(item, {**raw, name: {**current, key: previous[key]}})
        for change in ({"generation": 1}, {"sample": {"fps": 100}},
                       {"sample": {**raw["sample"], "warmup_start_field": 49}},
                       {"sample": {**raw["sample"], "start_field": 81}},
                       {"sample": {**raw["sample"], "end_field": raw["sample"]["end_field"] + 1}}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                observations.validate(item, raw | change)

    def test_browser_floppy_preflight_only_blocks_cases_using_the_fixed_window_geometry(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        dist = root / "dist"
        dist.mkdir()
        (dist / "test.wasm").write_bytes(b"fixture executable")
        write_browser_build(dist)
        mixed_game_case, floppy_read, floppy_write, floppy_engine = map(
            case, ("MX-FPS-04", "FL-FPS-04", "FL-FPS-08", "FL-FPS-03"),
        )

        def preflight(_, *, headless, directory, floppy):
            if floppy:
                raise RuntimeError("Floppy launch geometry unavailable")
            return {"headless": headless, "version": "fixture-browser"}

        with (patch.object(peak, "source_identity", return_value=SOURCE),
              patch.object(execution, "read_kickstart", return_value=MATCHING_ROM),
              patch.object(execution, "optional_path", return_value=None),
              patch.object(peak.floppy, "wasm_build_settings", return_value={"target": "wasm"}),
              patch.object(peak, "game_desktop") as desktop,
              patch.object(peak, "browser_preflight", side_effect=preflight) as browser,
              patch.object(execution, "build_browser_game", return_value=dist),
              patch.object(execution.Artifacts, "web", return_value=(dist, "hash"))):
            prepared = peak.prepare(root / "run", (mixed_game_case, floppy_read, floppy_write, floppy_engine),
                                    calibration=True)
        desktop.assert_called_once()
        self.assertEqual([call.kwargs for call in browser.call_args_list], [
            {"headless": False, "directory": root / "run", "floppy": False},
            {"headless": False, "directory": root / "run", "floppy": True},
            {"headless": True, "directory": root / "run", "floppy": False},
        ])
        self.assertEqual(set(prepared.setups), {mixed_game_case, floppy_engine})
        self.assertEqual(prepared.setup_errors, {
            floppy_read: "Floppy launch geometry unavailable", floppy_write: "Floppy launch geometry unavailable",
        })

    def test_mixed_game_requires_compatible_renderer_and_display(self):
        work = case("MX-FPS-02")
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        raw = {**mixed_game(100), "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE}
        value, runtime = observations.validate(work, raw)
        prepared = prepared_with((work,), root, references={})
        approval = {"approved": True, "approval": "fixture approval", "fps": value["fps"],
                    "unit": "fields/s", "tolerance": 0.05, "runtime": runtime,
                    "inputs": reference.compatibility(prepared.evidence_inputs(work))}
        prepared.references[work.id] = approval
        for change in ({}, {"renderer": "other renderer"}, {"display": {"pixels_per_point": 2.0, "screen_scale": "Fit"}}):
            with (self.subTest(change=change), patch.object(prepared, "verify_inputs"),
                  patch.object(prepared, "native_measurement", return_value=raw | change)):
                row = prepared.run_case(work)
                self.assertEqual(row["verdict"], "unverified" if change else "passed", row["reason"])
                self.assertEqual(row["peak"]["fps"], 100)
                if change:
                    self.assertIn("Game runtime differs", row["reason"])

    def test_wasm_build_targets_match_the_benchmark_and_record_artifact_digests(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        target = execution.WEB_MIXED_LOAD_FPS
        dist = root / target.module
        module_name = f"{target.module}_bg.wasm"
        module = b"\0asm\x01\0\0\0"

        def build(dist, args, *, env, **options):
            self.assertEqual(args, [sys.executable, str(root / "tools/web.py"), "build", "--engine-config",
                                    str(dist.with_suffix(".toml")), "--engine-example", "mixed_load_fps_wasm",
                                    "--output", str(dist)])
            self.assertNotIn("TRUNK_BUILD_FEATURES", env)
            self.assertEqual(env["CARGO_INCREMENTAL"], "0")
            self.assertTrue(options["windows_process_tree"])
            self.assertTrue(options["build_wasm"])
            config = tomllib.loads(Path(args[4]).read_text(encoding="utf-8"))
            self.assertEqual(config["build"]["target"], (root / target.html).as_posix())
            self.assertIs(config["build"]["filehash"], False)
            self.assertIs(config["build"]["inject_scripts"], False)
            dist.mkdir()
            (dist / module_name).write_bytes(module)
            (dist / "index.html").write_bytes(b"fixture launcher")
            write_browser_build(dist)

        web_build = execution.web_build
        with patch.dict(os.environ, {"CARGO_INCREMENTAL": "1"}, clear=True):
            digest = web_build(dist, target, root=root, execute=partial(build, dist))
        self.assertEqual(digest, execution.sha256(dist / module_name))
        self.assertEqual(peak.artifact_identity(dist)["files"], {
            file.name: execution.sha256(file) for file in dist.iterdir()
        })

        def stale_build(output, target):
            digest = web_build(output, target, root=root, execute=partial(build, output))
            # A custom section named x changes the digest while preserving a valid Wasm module.
            (output / module_name).write_bytes(module + b"\0\x02\x01x")
            return digest

        executable = root / "native-engine"
        executable.write_bytes(b"fixture executable")
        with (patch.object(peak, "source_identity", return_value=SOURCE),
              patch.object(execution, "build_settings", return_value={"profile": "release"}),
              patch.object(peak.floppy, "wasm_build_settings", return_value={"profile": "release"}),
              patch.object(peak, "browser_preflight", return_value={"version": "fixture-browser"}),
              patch.object(execution, "web_build", side_effect=stale_build),
              patch.object(peak.mixed_native_engine, "build_example", return_value=native_build_artifact(executable)),
              patch.object(peak.mixed_native_engine, "measure", return_value=mixed_engine()) as native_timer,
              patch.object(peak.Prepared, "browser_measurement") as browser_timer):
            prepared = peak.prepare(root / "run", (peak.MIXED_BROWSER, peak.MIXED_NATIVE), calibration=True)
            affected = prepared.run_case(peak.MIXED_BROWSER)
            self.assertEqual(affected["verdict"], "unverified")
            self.assertEqual(affected["reason"], "The browser Wasm files do not match their build record.")
            self.assertIsNone(affected["raw"])
            native_timer.assert_not_called()
            browser_timer.assert_not_called()
            independent = prepared.run_case(peak.MIXED_NATIVE)
        native_timer.assert_called_once_with(executable, env=None)
        self.assertEqual(independent["verdict"], "measured", independent["reason"])
        self.assertEqual(independent["peak"]["fps"], 100)

    def test_verified_candidate_inputs_detect_mutation_before_timing(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        rom = supply_rom(root)
        adf = root / "scene.adf"
        adf.write_bytes(b"fixture disk")
        executable = root / "amiga-studio"
        executable.write_bytes(b"fixture executable")
        item = case("MX-FPS-02")
        prepared = prepared_with((item,), root)
        prepared.settings = execution.Settings(rom, None, MATCHING_ROM)
        prepared.setups[item] = peak.CaseSetup(executable, adf, None, {
            "artifact": peak.artifact_identity(executable),
            "workload": {"rom_sha256": execution.sha256(rom), "adf_sha256": execution.sha256(adf)},
        })
        test_inputs = ((executable, "artifact changed"), (adf, "ADF changed"), (rom, "Kickstart image changed"))
        with patch.object(peak, "source_identity", return_value=SOURCE):
            prepared.verify_inputs(item)
            for path, reason in test_inputs:
                with self.subTest(path=path.name):
                    old = path.read_bytes()
                    path.write_bytes(b"changed")
                    with self.assertRaisesRegex(ValueError, reason):
                        prepared.verify_inputs(item)
                    path.write_bytes(old)
        with (patch.object(peak, "source_identity", return_value={**SOURCE, "dirty": False}),
              self.assertRaisesRegex(ValueError, "source checkout changed")):
            prepared.verify_inputs(item)

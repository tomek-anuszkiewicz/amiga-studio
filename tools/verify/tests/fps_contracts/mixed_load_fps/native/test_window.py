"""Exercise the native Game launch and its foreground request."""

import contextlib
from copy import deepcopy
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch

from kickstart_fixtures import ALTERED_ROM, MATCHING_ROM
from fps import execution, selection
from fps.mixed_load_fps import suite as fps

from ..fixtures import game_run, supply_rom


class MixedLoadFpsTests(unittest.TestCase):
    def test_native_game_launches_with_checked_bytes_and_requests_foreground(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        root = Path(directory).resolve()
        rom = supply_rom(root)
        program = root / "program.bin"
        program.write_bytes(b"fixture program")
        adf = root / "scene.adf"
        adf.write_bytes(b"fixture disk")
        executable = root / "fixture.exe"
        executable.write_bytes(b"fixture application")
        sample = {**game_run(), "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE}
        row = {}

        def launch(_command, *, env, **_):
            boot_rom = Path(env["AMIGA_GAME_FPS_ROM"])
            self.assertNotEqual(boot_rom, rom)
            self.assertEqual(boot_rom.read_bytes(), MATCHING_ROM)
            Path(env["AMIGA_GAME_FPS_RESULT"]).write_text(json.dumps(sample), encoding="utf-8")
            process = MagicMock()
            process.__enter__.return_value = process
            process.poll.return_value = None
            process.wait.return_value = 0
            return process

        with (
            patch.object(fps, "REPO_ROOT", root),
            patch.object(fps, "PROGRAM", program),
            patch.object(fps, "ADF", adf),
            patch.object(fps, "build_settings", return_value={}),
            patch.object(execution, "command") as build,
            patch.object(execution, "find_executable", return_value=str(executable)),
            patch.object(sys, "platform", "win32"),
            patch.object(execution.subprocess, "Popen", side_effect=launch),
            patch.object(execution, "windows_game_window", return_value=1),
            patch.object(execution, "request_windows_game_focus", return_value=False) as focus,
            contextlib.redirect_stdout(io.StringIO()) as console,
        ):
            settings = fps.load_settings()
            rom.write_bytes(ALTERED_ROM)
            fps.measure(row, "MX-FPS-02", root, settings, {})
        self.assertEqual(row["raw"], [sample] * fps.SERIES)
        self.assertEqual(row["launch_count"], 3)
        self.assertEqual(row["attempts"], [
            {"launch": 1, "raw_index": 0, "outcome": "valid"},
            {"launch": 2, "raw_index": 1, "outcome": "valid"},
            {"launch": 3, "raw_index": 2, "outcome": "valid"},
        ])
        self.assertNotIn("host", row["compatibility"])
        command = build.call_args.args[0]
        self.assertEqual(command[command.index("--features") + 1], "fps-benchmark")
        self.assertEqual([call.args for call in focus.call_args_list], [(1,)] * fps.SERIES)
        self.assertIn("Bring the Amiga Studio Game window to the foreground", console.getvalue())


def rate(fps_value):
    return {**game_run(fps_value * 10, 10.0), "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE}


def interrupted(event="initial_focus_timeout", stage="initial_focus"):
    report = {"generation": 0} if stage == "initial_focus" else rate(100)
    if "sample" in report:
        report["sample"] = None
    return {**report, "interruption": {"event": event, "stage": stage}}


class NativeLaunchAttempts(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.rom = supply_rom(self.root)
        program, adf = self.root / "program.bin", self.root / "scene.adf"
        program.write_bytes(b"fixture program")
        adf.write_bytes(b"fixture disk")
        executable = self.root / "game"
        executable.write_bytes(b"fixture application")
        self.reference = self.root / "reference.json"
        self.compatibility = {
            "workload": {
                "sha256": execution.sha256(program), "adf_sha256": execution.sha256(adf),
                "entry": "0x001000", "standard": "PAL", "memory_mib": 1, "model": "A500",
                "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE,
            },
            "build": {"features": ["fps-benchmark"]},
            "sampling": {"series": 3, "warmup": 32, "seconds": 10, "speed": 4.0,
                         "metric": "completed-emulated-fields"},
            "display": {"renderer": "fixture renderer", "pixels_per_point": 1.0, "screen_scale": "Fit"},
        }
        source = {"revision": "fixture"}
        self.enterContext(patch.multiple(fps, REPO_ROOT=self.root, PROGRAM=program, ADF=adf,
                                         REFERENCE=self.reference))
        self.enterContext(patch.object(execution, "TEMP_ROOT", self.root / "tmp"))
        self.enterContext(patch.object(execution, "source_identity", return_value=source))
        self.enterContext(patch.object(fps, "source_identity", return_value=source))
        self.enterContext(patch.object(fps, "build_settings", side_effect=lambda _: {}))
        self.enterContext(patch.object(execution, "build_game", return_value=executable))
        self.enterContext(patch.object(sys, "platform", "win32"))
        self.enterContext(patch.object(execution, "windows_game_window", return_value=1))
        self.enterContext(patch.object(execution, "request_windows_game_focus", return_value=True))
        self.write_reference()

    def write_reference(self, *, compatible=True, manual_boot=False):
        settings = deepcopy(self.compatibility)
        if manual_boot:
            settings["workload"]["boot_mode"] = "manual-setup-df0"
        if not compatible:
            settings["display"]["screen_scale"] = "One"
        self.reference.write_text(json.dumps({
            "schema": fps.SCHEMA,
            "cases": {"MX-FPS-02": {"reference_fps": 100, "tolerance": 0.05, "compatibility": settings}},
        }), encoding="utf-8")

    def run_case(self, outcomes, destination="run"):
        results = self.root / destination
        launches = []
        outcome_iter = iter(outcomes)

        def launch(args, *, env, stdout, **_):
            if launches:
                launches[-1][1].__exit__.assert_called_once()
            path = Path(env["AMIGA_GAME_FPS_RESULT"])
            process = MagicMock()
            process.__enter__.return_value = process
            process.wait.return_value = 0
            process.poll.return_value = None
            launches.append((path, process))
            outcome = next(outcome_iter)
            if outcome == "hanging":
                stdout.write(b"Waiting for the Game window to gain focus before starting the benchmark session.\n")
                stdout.flush()
                process.wait.side_effect = [subprocess.TimeoutExpired(args, 90), -9]
            elif outcome == "missing":
                process.wait.return_value = 2
            else:
                path.write_text(json.dumps(outcome), encoding="utf-8")
            return process

        with patch.object(execution.subprocess, "Popen", side_effect=launch), contextlib.redirect_stdout(io.StringIO()):
            code = selection.run(results, "mixed_load_fps", "MX-FPS-02", "native")
        self.assertEqual(len(launches), len(outcomes))
        report_path = results / "fps/mixed_load_fps-MX-FPS-02-native.json"
        row = json.loads(report_path.read_text(encoding="utf-8"))["cases"]["MX-FPS-02"]["native"]
        self.assertEqual(code, 0 if row["verdict"] == "passed" else 1)
        numbers = list(range(1, len(launches) + 1))
        self.assertEqual(row["launch_count"], len(launches))
        self.assertEqual([attempt["launch"] for attempt in row["attempts"]], numbers)
        self.assertEqual([path.parent.name for path, _ in launches], [f"game-{n}" for n in numbers])
        for _, process in launches:
            process.__exit__.assert_called_once()
        if outcomes[-1] == "hanging":
            launches[-1][1].kill.assert_called_once()
            self.assertEqual(launches[-1][1].wait.call_count, 2)
        return row, report_path

    def test_keeps_slow_samples_and_stops_at_the_third_valid_launch(self):
        row, _ = self.run_case([rate(80), rate(100), interrupted(), rate(102)])
        self.assertEqual([sample["fps"] for sample in row["samples"]], [80, 100, 102])
        self.assertEqual(row["verdict"], "passed")
        self.assertEqual(row["median_fps"], 100)
        self.assertEqual(row["attempts"][2], {
            "launch": 3, "raw_index": 2, "outcome": "interrupted",
            "event": "initial_focus_timeout", "stage": "initial_focus",
            "reason": "initial focus deadline expired",
        })
        self.assertEqual(row["compatibility"]["sampling"]["series"], 3)

    def test_focus_and_pointer_interruptions_allow_samples_on_launches_two_four_and_six(self):
        row, _ = self.run_case([
            interrupted(), rate(95), interrupted("focus_lost", "warmup"), rate(100),
            interrupted("pointer_moved", "timing"), rate(104),
        ])
        self.assertEqual(row["verdict"], "passed")
        self.assertEqual([sample["fps"] for sample in row["samples"]], [95, 100, 104])
        self.assertEqual([entry["outcome"] for entry in row["attempts"]],
                         ["interrupted", "valid"] * 3)
        self.assertEqual([entry["reason"] for entry in row["attempts"][::2]], [
            "initial focus deadline expired", "window lost focus during warmup", "pointer moved during timing",
        ])
        self.assertEqual([entry["raw_index"] for entry in row["attempts"]], list(range(6)))

    def test_six_launches_without_three_valid_samples_fail_without_a_median(self):
        for rates in ([100, 102], []):
            with self.subTest(rates=rates):
                row, _ = self.run_case([*(rate(value) for value in rates)] + [interrupted()] * (6 - len(rates)))
                self.assertEqual(row["verdict"], "failed")
                self.assertIsNone(row["median_fps"])
                self.assertEqual([sample["fps"] for sample in row.get("samples", [])], rates)
                self.assertEqual(row["launch_count"], 6)
                self.assertIn(f"Collected {len(rates)} of 3 valid samples", row["reason"])
        row, _ = self.run_case([rate(100)] * 3)
        self.assertEqual(row["launch_count"], 3)
        self.assertEqual([sample["fps"] for sample in row["samples"]], [100] * 3)

    def test_completed_verdicts_end_the_case_and_a_diagnostic_run_keeps_both_reports(self):
        failed, failed_path = self.run_case([interrupted(), rate(89), rate(90), rate(100)], "slow")
        self.assertEqual(failed["verdict"], "failed")
        self.assertEqual(failed["median_fps"], 90)
        self.assertIn("below reference", failed["reason"])
        original = failed_path.read_bytes()
        passed, passed_path = self.run_case([rate(100)] * 3, "diagnostic")
        self.assertEqual(passed["verdict"], "passed")
        self.assertNotEqual(passed_path, failed_path)
        self.assertEqual(failed_path.read_bytes(), original)
        self.write_reference(compatible=False)
        incompatible, _ = self.run_case([interrupted(), rate(99), rate(100), rate(101)])
        self.assertEqual(incompatible["verdict"], "unverified")
        self.assertEqual(incompatible["reason"], "Reference settings are incompatible")
        self.write_reference()
        capped, _ = self.run_case([interrupted(), rate(100), rate(190), rate(100)])
        self.assertEqual(capped["verdict"], "failed")
        self.assertIn("reached 190", capped["reason"])
        self.assertEqual(capped["samples"][1]["fps"], 190)
        self.assertIsNone(capped["reference_fps"])

    def test_library_measurement_remains_unverified_against_manual_boot_reference(self):
        self.write_reference(manual_boot=True)
        reference = self.reference.read_bytes()
        row, report_path = self.run_case([rate(99), rate(100), rate(101)], "library")
        self.assertEqual(row["verdict"], "unverified")
        self.assertEqual(row["median_fps"], 100)
        self.assertEqual(row["reason"], "Reference settings are incompatible")
        self.assertEqual(row["compatibility"]["workload"]["boot_mode"], execution.NATIVE_LIBRARY_BOOT_MODE)
        self.assertFalse(json.loads(report_path.read_bytes())["passed"])
        self.assertEqual(self.reference.read_bytes(), reference)

    def test_independent_failures_end_the_case_at_that_launch(self):
        fault = {"error": f"Guest fault while running {self.rom}"}
        fault_with_focus_loss = {**interrupted("focus_lost", "warmup"), **fault}
        faulty_evidence = interrupted("focus_lost", "warmup")
        faulty_evidence["guest_after"]["fault"] = 1
        invalid = rate(100)
        invalid["guest_after"]["work_loops"] = invalid["guest_before"]["work_loops"]
        invalid_with_movement = {**invalid, "interruption": {"event": "pointer_moved", "stage": "timing"}}
        regressing = interrupted("pointer_moved", "warmup")
        regressing["guest_after"]["cck"] = 90
        resized = interrupted("pointer_moved", "timing")
        resized["display"]["pixels_per_point"] = 2.0
        for failure, reason in [
            (fault, "Guest fault while running [private path]"),
            (fault_with_focus_loss, "Guest fault while running [private path]"),
            (faulty_evidence, "guest fault flag is set"),
            (invalid, "counters failed to advance"),
            (invalid_with_movement, "counters failed to advance"),
            (regressing, "counters went backwards"),
            (resized, "display settings differed between sessions"),
            ({**rate(100), "boot_mode": "manual-setup-df0"}, "did not confirm a Library launch"),
            ("missing", "exited 2 without a result"),
            ("hanging", "did not finish within 90 seconds"),
        ]:
            with self.subTest(reason=reason):
                row, _ = self.run_case([rate(100), failure])
                self.assertEqual(row["verdict"], "failed")
                self.assertEqual(row["launch_count"], 2)
                self.assertEqual(row["attempts"][1]["outcome"], "failed")
                self.assertEqual([sample["fps"] for sample in row["samples"]], [100])
                self.assertIn(reason, row["reason"])
                self.assertIn(reason, row["attempts"][1]["error"])
                self.assertNotIn(str(self.rom), json.dumps(row))
                if failure == "hanging":
                    self.assertEqual(row["attempts"][1]["stage"], "unknown")
                    self.assertNotIn("event", row["attempts"][1])

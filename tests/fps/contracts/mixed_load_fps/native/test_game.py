"""Exercise the native Game launch, foreground request and work validation."""

from contextlib import redirect_stdout
from copy import deepcopy
from io import StringIO
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import MagicMock, patch

from kickstarts.rom_checksum_fixture import ALTERED_ROM, MATCHING_ROM
from fps import execution, field_trace, peak
from fps.mixed_load_fps import suite

from ..fixtures import game_run, supply_rom
from contracts.fixtures import case, prepared_with


class MixedLoadFpsTests(unittest.TestCase):
    def test_native_game_launches_once_with_checked_bytes_and_requests_foreground(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        rom = supply_rom(root)
        settings = execution.Settings(rom, None, execution.read_kickstart(root))
        adf = suite.ADF
        self.assertEqual(adf.relative_to(execution.REPO_ROOT).as_posix(),
                         "tests/fps/mixed_load_fps/fixtures/mixed_load_fps.adf")
        self.assertEqual(adf.stat().st_size, 880 * 1024)
        game = case("MX-FPS-02")
        raw = {**game_run(), "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE}
        runner = prepared_with([game], root)
        runner.settings = settings
        inputs = {**runner.evidence_inputs(game), "workload": {"adf_sha256": execution.sha256(adf)}}
        runner.setups[game] = peak.CaseSetup(root / "fixture.exe", adf, None, inputs)

        def launch(command, *, env, **_):
            self.assertEqual(command, [str(root / "fixture.exe")])
            boot_rom = Path(env["AMIGA_GAME_FPS_ROM"])
            self.assertNotEqual(boot_rom, rom)
            self.assertEqual(boot_rom.read_bytes(), MATCHING_ROM)
            self.assertEqual(Path(env["AMIGA_GAME_FPS_ADF"]), adf)
            self.assertEqual(env["AMIGA_GAME_FPS_PEAK"], "1")
            Path(env["AMIGA_GAME_FPS_RESULT"]).write_text(json.dumps(raw), encoding="utf-8")
            process = MagicMock()
            process.__enter__.return_value = process
            process.poll.return_value = None
            process.wait.return_value = 0
            return process

        # The child receives the verified copy. The outer runner separately
        # checks that the original input has not changed before timing.
        rom.write_bytes(ALTERED_ROM)
        with (patch.object(runner, "verify_inputs"),
              patch.object(execution.sys, "platform", "win32"),
              patch.object(execution.subprocess, "Popen", side_effect=launch) as process,
              patch.object(execution, "windows_game_window", return_value=1),
              patch.object(execution, "request_windows_game_focus", return_value=False) as focus,
              redirect_stdout(StringIO()) as console):
            result = runner.run_case(game)
        process.assert_called_once()
        focus.assert_called_once_with(1)
        self.assertIn("Bring the Amiga Studio Game window to the foreground", console.getvalue())
        self.assertEqual(result["verdict"], "measured", result["reason"])
        self.assertEqual(result["raw"], raw)
        self.assertEqual(result["peak"], field_trace.peak(raw["field_boundaries_ns"]))

    def test_initial_focus_and_pointer_interruption_keep_the_observed_stage(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        game = case("MX-FPS-02")
        runner = prepared_with([game], directory)
        for event, stage, raw in (
            ("initial_focus_timeout", "initial_focus", {"generation": 0}),
            ("pointer_moved", "timing", {**game_run(), "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE}),
        ):
            raw.update(sample=None, interruption={"event": event, "stage": stage})
            with (self.subTest(event=event), patch.object(runner, "verify_inputs"),
                  patch.object(runner, "native_measurement", return_value=raw) as measure):
                result = runner.run_case(game)
            measure.assert_called_once()
            self.assertEqual(result["verdict"], "unverified", result["reason"])
            self.assertIn(f"{event} during {stage}", result["reason"])
            self.assertIsNone(result["peak"])
            self.assertEqual(result["raw"]["interruption"], raw["interruption"])

    def test_invalid_work_does_not_acquire_a_reference_verdict(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        game = case("MX-FPS-02")
        raw = {**game_run(), "boot_mode": execution.NATIVE_LIBRARY_BOOT_MODE}
        runner = prepared_with([game], directory)
        changes = (
            ({"guest_after": {**raw["guest_after"], "fault": 1}}, "guest fault"),
            ({"error": "Display setup changed"}, "Display setup changed"),
            ({"sample": {**raw["sample"], "speed": 1}}, "4x speed"),
            ({"field_boundaries_ns": raw["field_boundaries_ns"][:-1]}, "ended before"),
        )
        for change, reason in changes:
            with (self.subTest(reason=reason), patch.object(runner, "verify_inputs"),
                  patch.object(runner, "native_measurement", return_value=deepcopy(raw) | change) as measure):
                result = runner.run_case(game)
            measure.assert_called_once()
            self.assertEqual(result["verdict"], "failed")
            self.assertIn(reason, result["reason"])
            self.assertIsNone(result["peak"])
            self.assertIsNone(result["reference"])

"""Check the native floppy Game launch arguments."""

from pathlib import Path
import unittest
from unittest.mock import patch

from fps.floppy_fps.native import game

from contracts.floppy_fps.fixtures import case_observations


class FloppyNativeGameTests(unittest.TestCase):
    def test_native_game_receives_the_disposable_disk_and_selected_workload(self):
        executable = Path("build") / "amiga-studio"
        rom = Path("boot") / "checked.rom"
        for case, workload in (("FL-FPS-02", "read"), ("FL-FPS-06", "write")):
            with self.subTest(workload=workload):
                sample = Path("samples") / case
                disposable = sample / f"{workload}.adf"
                observations = case_observations(case, 100)
                with patch.object(game, "native_game", return_value=observations) as launch:
                    result = game.measure(executable, disposable, rom, workload)

                launch.assert_called_once_with(
                    str(executable), sample / "game", rom, adf=disposable,
                    extra_env={"AMIGA_GAME_FPS_PEAK": "1", "AMIGA_FLOPPY_FPS": workload}, environment=None,
                )
                self.assertEqual(result, observations)

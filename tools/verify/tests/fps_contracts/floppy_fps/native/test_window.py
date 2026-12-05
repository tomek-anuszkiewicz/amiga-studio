"""Check the native floppy Game launch arguments."""

from pathlib import Path
import sys
import unittest
from unittest.mock import patch

# Directory discovery can import this module without a parent package.
test_root = str(Path(__file__).resolve().parents[3])
if test_root not in sys.path:
    sys.path.insert(0, test_root)

from fps.floppy_fps.native import window

from fps_contracts.floppy_fps.fixtures import case_observations


class FloppyNativeGameTests(unittest.TestCase):
    def test_native_game_receives_the_disposable_disk_and_selected_workload(self):
        executable = Path("build") / "amiga-studio"
        rom = Path("boot") / "checked.rom"
        for case, workload in (("FD-FPS-06", "read"), ("FD-FPS-07", "write")):
            with self.subTest(workload=workload):
                sample = Path("samples") / case
                disposable = sample / f"{workload}.adf"
                observations = case_observations(case, 100)
                with patch.object(window, "native_game", return_value=observations) as launch:
                    result = window.measure(executable, disposable, rom, workload)

                launch.assert_called_once_with(
                    str(executable), sample / "game", rom, adf=disposable,
                    extra_env={"AMIGA_FLOPPY_FPS": workload},
                )
                self.assertEqual(result, observations)

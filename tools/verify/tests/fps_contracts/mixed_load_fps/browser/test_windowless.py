"""Exercise the reference work collected for the browser engine case."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from fps import execution
from fps.mixed_load_fps import suite as mixed_load_fps


class FpsSelectionTests(unittest.TestCase):
    def test_browser_engine_case_collects_native_work_separately_from_selected_results(self):
        observations = {"guest_before": {}, "guest_after": {}, "emulated_ccks_per_series": 500}
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            reference = directory / "unused.json"
            settings = execution.Settings(directory / "unused.rom", None, None)

            def measure(row, case, _directory, _settings, native, *, artifacts):
                if case == "FPS-02":
                    self.assertEqual(native["raw"], observations)
                row["raw"] = observations
                row["samples"] = [{"count": 120, "seconds": 1.2, "fps": 100.0} for _ in range(3)]

            with (patch.object(mixed_load_fps, "source_identity", return_value={}),
                  patch.object(mixed_load_fps, "REFERENCE", reference),
                  patch.object(mixed_load_fps, "measure", side_effect=measure) as measured):
                rows, evidence = mixed_load_fps.measure_cases(
                    ["FPS-02"], directory, {}, execution.Artifacts(directory), settings=settings,
                )
            self.assertEqual([call.args[1] for call in measured.call_args_list], ["FPS-01", "FPS-02"])
            self.assertEqual(list(rows), ["FPS-02"])
            self.assertEqual(evidence["FPS-01"]["raw"], observations)

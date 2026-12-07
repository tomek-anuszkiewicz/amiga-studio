"""Exercise the browser worker and its native support measurement."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from contracts.fixtures import mixed_engine, prepared_with
from fps import peak
from fps.mixed_load_fps.browser import engine


class BrowserMixedLoadEngineTests(unittest.TestCase):
    def test_start_worker_with_the_peak_module_query(self):
        browser = object()
        with patch.object(engine, "browser_bench", return_value={"mode": "peak"}) as worker:
            self.assertEqual(engine.measure("http://localhost/", browser), {"mode": "peak"})
        worker.assert_called_once_with("http://localhost/", browser, "mixed_load_fps_worker.js?peak")

    def test_browser_engine_uses_one_native_run_and_requires_matching_guest_work(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        native, browser = peak.MIXED_NATIVE, peak.MIXED_BROWSER
        prepared = prepared_with((native, browser), directory)
        prepared.selected = {browser}
        native_raw, browser_raw = mixed_engine(), mixed_engine(110)
        browser_raw["browser_version"] = "fixture-browser"
        with (patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", return_value=native_raw) as native_timer,
              patch.object(prepared, "browser_measurement", return_value=browser_raw) as browser_timer):
            row = prepared.run_case(browser)
        native_timer.assert_called_once()
        browser_timer.assert_called_once()
        self.assertEqual(row["verdict"], "measured", row["reason"])
        self.assertEqual(row["case_id"], "MX-FPS-03")
        self.assertEqual(row["native_support"]["case_id"], "MX-FPS-01")
        self.assertEqual(row["native_support"]["raw"], native_raw)
        self.assertEqual(row["peak"]["fps"], 110.0)

        browser_raw["checkpoint"]["pc"] += 2
        with (patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", return_value=native_raw),
              patch.object(prepared, "browser_measurement", return_value=browser_raw)):
            row = prepared.run_case(browser)
        self.assertEqual(row["verdict"], "failed")
        self.assertIn("guest work differs in pc", row["reason"])

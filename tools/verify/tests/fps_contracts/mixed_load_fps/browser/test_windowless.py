"""Exercise the reference work collected for the browser engine case."""

from contextlib import nullcontext, redirect_stdout
import hashlib
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from fps import execution, selection
from fps.mixed_load_fps import suite as mixed_load_fps


class FpsSelectionTests(unittest.TestCase):
    def test_browser_engine_uses_one_native_run_and_requires_matching_guest_work(self):
        observations = {
            "mode": "bench", "standard": "Pal", "warmup_fields": 32, "fields_per_series": 120,
            "emulated_ccks_per_series": 500, "height": 256, "width": 320, "pc": 4096,
            "guest_before": {"fault": 0, "fields": 1, "work_loops": 10},
            "guest_after": {"fault": 0, "fields": 2, "work_loops": 20},
            "series_seconds": [1.2, 1.2, 1.2],
        }
        source = {"revision": "fixture"}
        for both, mismatch in ((False, False), (True, False), (False, True)):
            with (self.subTest(both_engine_cases=both, mismatched_work=mismatch),
                  tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO())):
                root = Path(temporary)
                program = root / "program.bin"
                program.write_bytes(b"fixture program")
                settings = execution.Settings(root / "unused.rom", None, None)
                compatibility = {
                    "workload": {"sha256": hashlib.sha256(program.read_bytes()).hexdigest(),
                                 "entry": "0x001000", "standard": "PAL", "memory_mib": 1,
                                 "model": "A500", "rom": False, "disk": False},
                    "build": {},
                    "sampling": {"series": 3, "warmup": 32, "fields": 120},
                }
                references = {case: {"compatibility": compatibility, "reference_fps": 100, "tolerance": 0.05}
                              for case in ("MX-FPS-01", "MX-FPS-03")}
                browser_work = {**observations, "emulated_ccks_per_series": 501} if mismatch else observations
                modules = {"playwright.sync_api": SimpleNamespace(sync_playwright=nullcontext)}
                with (patch.dict(sys.modules, modules),
                      patch.object(execution, "TEMP_ROOT", root / "runs"),
                      patch.object(execution, "source_identity", return_value=source),
                      patch.object(execution, "distribution_server", return_value=nullcontext),
                      patch.object(execution.Artifacts, "web", return_value=(root / "dist", "wasm digest")),
                      patch.object(mixed_load_fps, "source_identity", return_value=source),
                      patch.object(mixed_load_fps, "PROGRAM", program),
                      patch.object(mixed_load_fps, "load_reference", return_value=(references, None)),
                      patch.object(mixed_load_fps, "load_settings", return_value=settings),
                      patch.object(mixed_load_fps, "build_settings", return_value={}),
                      patch.object(mixed_load_fps.native_windowless, "measure",
                                   return_value=(observations, "native digest")) as native,
                      patch.object(mixed_load_fps.browser_windowless, "measure", return_value=browser_work) as browser):
                    selector = "engine" if both else "MX-FPS-03"
                    self.assertEqual(selection.run(root, "mixed_load_fps", selector, "both"), int(mismatch))
                native.assert_called_once()
                browser.assert_called_once()
                report = json.loads((root / f"fps/mixed_load_fps-{selector}-both.json").read_bytes())
                rows = report["cases"]
                self.assertEqual(tuple(rows), ("MX-FPS-01", "MX-FPS-03") if both else ("MX-FPS-03",))
                if both:
                    self.assertEqual(report["supporting_evidence"], {})
                    self.assertEqual(rows["MX-FPS-01"]["native"]["raw"], observations)
                else:
                    evidence = report["supporting_evidence"]
                    self.assertEqual(tuple(evidence), ("MX-FPS-01",))
                    self.assertEqual(evidence["MX-FPS-01"]["raw"], observations)
                browser_row = rows["MX-FPS-03"]["browser"]
                self.assertEqual(browser_row["artifact_sha256"], "wasm digest")
                self.assertEqual(browser_row["verdict"], "failed" if mismatch else "passed")
                if mismatch:
                    self.assertIn("Native and browser guest work differs in emulated_ccks_per_series",
                                  browser_row["reason"])

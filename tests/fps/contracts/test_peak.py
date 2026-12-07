"""Check FPS measurement and comparison through prepared cases."""

from copy import deepcopy
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import contracts
from fps import execution, observations, peak as runner_peak, reference, selection
from contracts.fixtures import SOURCE, case, mixed_engine, floppy_game_write, prepared_with


class PeakFpsTests(unittest.TestCase):
    def test_native_game_write_checks_the_managed_library_disk(self):
        item = case("FL-FPS-06")
        pristine = bytes(880 * 1024)
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            disposable = directory / "input.adf"
            disposable.write_bytes(pristine)
            relative = Path("library/game/disks/managed.adf")
            saved = directory / "game" / relative
            saved.parent.mkdir(parents=True)
            saved.write_bytes(pristine[:10752] + observations.floppy.WRITE_PATTERN + pristine[11264:])
            raw = floppy_game_write(pristine)
            raw.pop("reopened_adf")
            raw.update(boot_mode=execution.NATIVE_LIBRARY_BOOT_MODE, managed_disk=relative.as_posix())
            prepared = prepared_with([item], directory)
            inputs = {"workload": {"adf_sha256": execution.sha256(disposable)}}
            prepared.setups[item] = runner_peak.CaseSetup(directory / "executable", disposable, disposable, inputs)
            result = {}
            with (patch.object(prepared, "verify_inputs"),
                  patch.object(prepared, "native_measurement", return_value=raw)):
                prepared.observe(item, result)
            self.assertEqual(disposable.read_bytes(), pristine)
            self.assertEqual(result["raw"]["external_adf"], observations.disk_observations(saved.read_bytes()))
            self.assertEqual(observations.validate(item, raw, pristine)[0]["fps"], 100.0)
            with self.assertRaisesRegex(ValueError, "confirm a Library launch"):
                observations.validate(item, {**raw, "boot_mode": "manual-setup-df0"}, pristine)

    def test_missing_reference_keeps_a_measured_peak_unverified(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            artifact = root / "candidate"
            artifact.write_bytes(b"fixture executable")
            raw = mixed_engine()
            item = runner_peak.MIXED_NATIVE
            with (patch.dict(runner_peak.REFERENCE_PATHS, {selection.MIXED_LOAD_FPS: root / "missing.json"}),
                  patch.object(runner_peak, "source_identity", return_value=SOURCE),
                  patch.object(execution, "build_settings", return_value={"profile": "release"}),
                  patch.object(runner_peak.mixed_native_engine, "build_example", return_value=artifact),
                  patch.object(runner_peak.mixed_native_engine, "measure", return_value=raw) as measure):
                prepared = runner_peak.prepare(root / "output", [item])
                result = prepared.run_case(item)
            measure.assert_called_once_with(artifact)
            self.assertEqual(result["verdict"], "unverified")
            self.assertIn("reference file is missing", result["reason"])
            self.assertEqual(result["raw"], raw)
            self.assertEqual(result["peak"]["fps"], 100)
            self.assertIsNone(result["reference"])

    def test_local_build_settings_keep_valid_measurement_unverified(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        item = runner_peak.MIXED_NATIVE
        prepared = prepared_with([item], root, references={})
        prepared.setups[item].inputs["build"] = {"profile": "release", "local_overrides": True}
        prepared.references[item.id] = {
            "approved": True, "approval": "fixture approval", "fps": 100, "unit": "fields/s",
            "tolerance": 0.05, "inputs": reference.compatibility(prepared.evidence_inputs(item)), "runtime": {},
        }
        with (patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", return_value=mixed_engine()) as measure):
            result = prepared.run_case(item)
        measure.assert_called_once()
        self.assertEqual(result["peak"]["fps"], 100)
        self.assertEqual(result["verdict"], "unverified")
        self.assertEqual(result["reason"], execution.LOCAL_OVERRIDES_REASON)

    def test_reuse_checks_both_engine_traces_without_timing(self):
        with tempfile.TemporaryDirectory() as temporary:
            runner = prepared_with((runner_peak.MIXED_NATIVE, runner_peak.MIXED_BROWSER), Path(temporary))
            native, browser = mixed_engine(), mixed_engine(110)
            browser["browser_version"] = "fixture-browser"
            with (patch.object(runner, "verify_inputs"),
                  patch.object(runner, "native_measurement", return_value=native) as native_timer,
                  patch.object(runner, "browser_measurement", return_value=browser) as browser_timer):
                native_result = runner.run_case(runner_peak.MIXED_NATIVE)
                browser_result = runner.run_case(runner_peak.MIXED_BROWSER)
                self.assertEqual(native_result["verdict"], "measured")
                self.assertEqual(browser_result["verdict"], "measured")
                self.assertEqual(browser_result["native_support"]["source"], SOURCE)
                self.assertEqual(browser_result["native_support"]["raw"], native)
                self.assertEqual(runner.compare_case(runner_peak.MIXED_NATIVE, native_result)["verdict"], "measured")
                self.assertEqual(runner.compare_case(runner_peak.MIXED_BROWSER, browser_result)["verdict"], "measured")
                mismatched = deepcopy(browser_result)
                mismatched["native_support"]["raw"]["checkpoint"]["pc"] += 2
                bad = runner.compare_case(runner_peak.MIXED_BROWSER, mismatched)
                self.assertEqual(bad["verdict"], "failed")
                self.assertIn("guest work differs in pc", bad["reason"])
                browser_result["raw"] = {"peak": 110}
                bad = runner.compare_case(runner_peak.MIXED_BROWSER, browser_result)
                self.assertEqual(bad["verdict"], "failed")
                self.assertIn("Incomplete", bad["reason"])
                native_timer.assert_called_once()
                browser_timer.assert_called_once()


if __name__ == "__main__":
    unittest.main()

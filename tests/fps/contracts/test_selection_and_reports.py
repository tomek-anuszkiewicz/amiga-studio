"""Exercise FPS selection and saved reports with deterministic measurements."""

from contextlib import redirect_stdout
from copy import deepcopy
from io import StringIO
from itertools import product
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from contracts.fixtures import FPS_CASES, SOURCE, case, mixed_engine, prepared_with
from contracts.floppy_fps.fixtures import case_observations
from fps import execution, field_trace, peak, reference, runner, selection


def approved(inputs, fps=100):
    return {"approved": True, "approval": "fixture approval", "fps": fps, "inputs": reference.compatibility(inputs),
            "unit": "fields/s", "runtime": {}, "tolerance": 0.05}


class FpsSelectionTests(unittest.TestCase):
    def test_selects_all_groups_platforms_and_suites_in_catalogue_order(self):
        for suite, group, platform in product(selection.SUITES, (None, *selection.GROUPS), selection.PLATFORMS):
            with self.subTest(suite=suite, group=group, platform=platform):
                expected = tuple((case_id, host, workload) for owner, case_id, host, role, workload in FPS_CASES
                                 if suite in ("all", owner) and group in (None, role) and platform in ("all", host))
                cases = selection.select_cases(suite, group, platform)
                self.assertEqual(tuple((item.id, item.platform, item.workload) for item in cases), expected)

    def test_exact_case_rejects_an_opposing_platform_or_suite(self):
        for suite, case_id, platform, _, _ in FPS_CASES:
            with self.subTest(case=case_id):
                self.assertEqual(selection.select_cases(suite, case_id), (case(case_id),))
                other = "native" if platform == "browser" else "browser"
                with self.assertRaisesRegex(ValueError, f"has no {other} cases"):
                    selection.select_cases(suite, case_id, other)
                other_suite = selection.FLOPPY_FPS if suite == selection.MIXED_LOAD_FPS else selection.MIXED_LOAD_FPS
                with self.assertRaisesRegex(ValueError, f"Unknown FPS case or group '{case_id}'"):
                    selection.select_cases(other_suite, case_id)

    def test_inventory_lists_ids_roles_platforms_and_descriptions(self):
        with redirect_stdout(StringIO()) as console:
            self.assertEqual(runner.inventory(selection.CASES), 0)
        lines = console.getvalue().splitlines()
        self.assertEqual(len(lines), 18)
        for (_, case_id, platform, group, _), line in zip(FPS_CASES, lines):
            prefix = f"{case_id} ({platform}, {group}) "
            self.assertTrue(line.startswith(prefix))
            self.assertTrue(line.removeprefix(prefix))


class FpsReportTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.console = StringIO()
        self.enterContext(redirect_stdout(self.console))

    def read_report(self, parent):
        [path] = (parent / "fps").glob(f"*/{runner.REPORT}")
        return json.loads(path.read_bytes())

    def test_check_runs_later_cases_after_unverified_and_failed_results(self):
        cases = tuple(map(case, ("MX-FPS-01", "MX-FPS-02", "FL-FPS-01", "FL-FPS-09", "FL-FPS-11", "FL-FPS-13")))
        native, unavailable, bad_work, slow, no_reference, passing = cases
        prepared = prepared_with(cases, self.root, references={})
        prepared.references.update({item.id: approved(prepared.evidence_inputs(item)) for item in cases})
        prepared.references[native.id]["inputs"]["launch_mode"] = "different launch mode"
        del prepared.references[no_reference.id]
        del prepared.setups[unavailable]
        prepared.setup_errors[unavailable] = "Interactive desktop unavailable"
        fault = case_observations(bad_work.id, 100)
        fault["sample"]["end"]["guest"]["fault"] = 1
        raw = {native: mixed_engine(), bad_work: fault, slow: case_observations(slow.id, 90),
               no_reference: case_observations(no_reference.id, 100), passing: case_observations(passing.id, 104)}
        with (patch.object(peak, "prepare", return_value=prepared),
              patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", side_effect=lambda item, _: raw[item]) as measure):
            self.assertEqual(runner.run(cases, self.root, check=True), 1)
        self.assertEqual([call.args[0] for call in measure.call_args_list],
                         [native, bad_work, slow, no_reference, passing])
        report = self.read_report(self.root)
        self.assertEqual(report["status"], "failed")
        self.assertEqual(report["source"], SOURCE)
        self.assertEqual(report["pending"], [])
        self.assertEqual([row["case_id"] for row in report["cases"]], [item.id for item in cases])
        self.assertEqual([row["verdict"] for row in report["cases"]],
                         ["unverified", "unverified", "failed", "failed", "unverified", "passed"])
        incompatible_row, unavailable_row, fault_row, slow_row, missing_row, passing_row = report["cases"]
        self.assertEqual(incompatible_row["raw"], raw[native])
        self.assertEqual(incompatible_row["reference"]["fps"], 100)
        self.assertIn("incompatible", incompatible_row["reason"])
        self.assertEqual(unavailable_row["reason"], "Interactive desktop unavailable")
        self.assertIsNone(unavailable_row["inputs"])
        self.assertIn("recorded a fault", fault_row["reason"])
        self.assertIn("outside", slow_row["reason"])
        self.assertEqual(slow_row["comparison"]["minimum_fps"], 95)
        self.assertEqual(missing_row["peak"]["fps"], 100)
        self.assertIsNone(missing_row["reference"])
        self.assertEqual(passing_row["peak"], field_trace.peak(raw[passing]["field_boundaries_ns"]))
        self.assertIn("[INFO] MX-FPS-01 unverified, 100.000 FPS, approved 100.000 FPS", self.console.getvalue())
        self.assertIn("[INFO] FL-FPS-13 passed, 104.000 FPS, approved 100.000 FPS", self.console.getvalue())

    def test_interruption_preserves_completed_rows_and_leaves_later_rows_pending(self):
        cases = tuple(map(case, ("FL-FPS-01", "FL-FPS-09", "FL-FPS-11")))
        prepared = prepared_with(cases, self.root)
        with (patch.object(peak, "prepare", return_value=prepared),
              patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", side_effect=[
                  case_observations(cases[0].id, 100), KeyboardInterrupt(),
              ]) as measure):
            self.assertEqual(runner.run(cases, self.root), 130)
        self.assertEqual([call.args[0] for call in measure.call_args_list], list(cases[:2]))
        report = self.read_report(self.root)
        self.assertEqual(report["status"], "interrupted")
        self.assertEqual(report["pending"], [item.id for item in cases[1:]])
        [completed] = report["cases"]
        self.assertEqual(completed["case_id"], cases[0].id)
        self.assertEqual(completed["verdict"], "measured")
        self.assertEqual(completed["peak"]["fps"], 100)

    def test_invalid_json_observation_keeps_later_measurements_publishable(self):
        cases = tuple(map(case, ("FL-FPS-01", "FL-FPS-09")))
        prepared = prepared_with(cases, self.root)
        malformed = {"field_boundaries_ns": [[40, float("nan")]]}
        with (patch.object(peak, "prepare", return_value=prepared),
              patch.object(prepared, "verify_inputs"),
              patch.object(prepared, "native_measurement", side_effect=[
                  malformed, case_observations(cases[1].id, 100),
              ])):
            self.assertEqual(runner.run(cases, self.root), 1)
        failed, finished = self.read_report(self.root)["cases"]
        self.assertEqual(failed["verdict"], "failed")
        self.assertIn("cannot be saved as JSON", failed["reason"])
        self.assertEqual(finished["verdict"], "measured")
        self.assertEqual(finished["peak"]["fps"], 100)

    def test_compare_recomputes_peak_and_keeps_original_report(self):
        item = case("MX-FPS-01")
        raw = mixed_engine()
        measured = prepared_with((item,), self.root)
        checked = prepared_with((item,), self.root, references={})
        checked.references[item.id] = approved(checked.evidence_inputs(item))
        with (patch.object(peak, "prepare", return_value=measured),
              patch.object(measured, "verify_inputs"),
              patch.object(measured, "native_measurement", return_value=raw) as measure):
            self.assertEqual(runner.run((item,), self.root), 0)
        measure.assert_called_once()
        [original] = (self.root / "fps").glob(f"*/{runner.REPORT}")
        report = json.loads(original.read_bytes())
        [row] = report["cases"]
        row["peak"]["fps"] = 5000
        row["verdict"] = "failed"
        data = json.dumps(report).encode()
        original.write_bytes(data)
        with (patch.object(execution, "TEMP_ROOT", self.root / "compared"),
              patch.object(peak, "prepare", return_value=checked),
              patch.object(checked, "verify_inputs"),
              patch.object(checked, "native_measurement") as second_measure):
            self.assertEqual(runner.compare(original.parent), 0)
            second_measure.assert_not_called()
        [report_path] = (self.root / "compared").glob(f"*/{runner.REPORT}")
        report = json.loads(report_path.read_bytes())
        self.assertEqual(report["mode"], "compare")
        [rerun] = report["cases"]
        self.assertEqual(rerun["verdict"], "passed")
        self.assertEqual(rerun["raw"], raw)
        self.assertEqual(rerun["peak"], field_trace.peak(raw["field_boundaries_ns"]))
        self.assertEqual(original.read_bytes(), data)

    def test_report_directory_cannot_overwrite_a_rom_file(self):
        rom = self.root / "fixture.rom"
        original = b"fixture Kickstart"
        rom.write_bytes(original)
        with patch.object(peak, "prepare") as prepare:
            self.assertEqual(runner.run((case("MX-FPS-02"),), rom), 1)
        prepare.assert_not_called()
        self.assertEqual(rom.read_bytes(), original)

"""Check native floppy FPS command dispatch and report verdicts."""

from contextlib import redirect_stdout
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

# Directory discovery can import this module without a parent package.
test_root = str(Path(__file__).resolve().parents[3])
if test_root not in sys.path:
    sys.path.insert(0, test_root)

from cli import parse_args
from commands import select_phases
from fps.floppy_fps import suite as fps
from fps.floppy_fps.native import windowless as native_engine
from verify import main as verify_main

from fps_contracts.floppy_fps.fixtures import (
    NATIVE_CASES, COMMIT_CASES, EXPECTED_WORKLOADS, MILESTONE_CASES,
    case_observations, compatibility,
)


class FloppyFpsTests(unittest.TestCase):
    def run_worker(self, command, scope, observations, references):
        with tempfile.TemporaryDirectory() as directory, redirect_stdout(StringIO()) as console:
            staging = Path(directory)
            reference = staging / "reference.json"
            if references is not None:
                reference.write_text(json.dumps({"schema": 1, "cases": references}), encoding="utf-8")
            workers = []
            if command is not None:
                _, parsed = parse_args(command)
                workers = [argv[2:] for _, group in select_phases(parsed, results_dir=staging)
                           for _, argv, _ in group if argv[2:3] == ["--_floppy-fps"]]
                self.assertEqual(len(workers), 1)
            else:
                workers = [["--_floppy-fps", scope, str(staging)]]

            def measure(case, row, _directory, _build, _executable, _rom):
                raw = observations[case]
                row.update(compatibility=compatibility(case), observations=raw)
                row["fps"] = fps.validate_sample(case, raw)

            with (patch.object(fps, "source_identity", return_value={"revision": "test"}),
                  patch.object(fps, "build_settings", return_value={}),
                  patch.object(native_engine, "build_example", return_value="example") as engine,
                  patch.object(fps, "build_game", return_value="game") as game,
                  patch.object(fps, "read_kickstart", return_value=b"synthetic ROM"),
                  patch.object(native_engine, "command") as auxiliary,
                  patch.object(fps, "measure", side_effect=measure) as measured,
                  patch.object(fps, "REFERENCE", reference),
                  patch.object(fps, "TEMP_ROOT", staging / "samples")):
                exit_code = verify_main(workers[0])
            name = "result.json" if scope == "all" else f"{scope}.json"
            report = json.loads((staging / "floppy-fps" / name).read_bytes())
            self.assertEqual(report["scope"], scope)
            self.assertEqual([call.args[0] for call in measured.call_args_list], list(report["cases"]))
            self.assertEqual(game.call_count, int(any(case in MILESTONE_CASES for case in report["cases"])))
            self.assertEqual(engine.call_count, int(any(case in COMMIT_CASES for case in report["cases"])))
            auxiliary.assert_not_called()
            return exit_code, report, console.getvalue()

    def test_legacy_worker_scopes_and_focused_commands_use_selected_references(self):
        rates = {case: 100.0 + 10 * index for index, case in enumerate(NATIVE_CASES)}
        references = {case: {"reference_fps": rate - 1, "compatibility": compatibility(case)}
                      for case, rate in rates.items()}
        observations = {case: case_observations(case, rate) for case, rate in rates.items()}
        for command, scope, selected in (
            (None, "commit", COMMIT_CASES),
            (None, "milestone", MILESTONE_CASES),
            (["test", "fps", "floppy_fps", "all"], "all", NATIVE_CASES),
            (["test", "fps", "FL-FPS-09", "engine", "--platform", "native"], "FL-FPS-09", ("FL-FPS-09",)),
        ):
            with self.subTest(scope=scope):
                code, report, console = self.run_worker(command, scope, observations, references)
                self.assertEqual(code, 0)
                self.assertTrue(report["passed"])
                self.assertEqual(tuple(report["cases"]), selected)
                for case, row in report["cases"].items():
                    self.assertEqual(row["workload"], EXPECTED_WORKLOADS[case])
                    self.assertEqual(row["fps"], rates[case])
                    self.assertEqual(row["reference_fps"], rates[case] - 1)
                    self.assertEqual(row["verdict"], "passed")
                    self.assertIn(f"{case} {row['workload']} passed, {rates[case]:.3f} FPS", console)

    def test_write_cases_pass_at_129_fps_against_matching_129_and_128_references(self):
        for case in ("FL-FPS-05", "FL-FPS-06"):
            observations = {case: case_observations(case, 129)}
            command = ["test", "fps", case, "all", "--platform", "native"]
            for baseline in (129, 128):
                with self.subTest(case=case, reference_fps=baseline):
                    references = {case: {"reference_fps": baseline, "compatibility": compatibility(case)}}
                    code, report, _ = self.run_worker(command, case, observations, references)
                    self.assertEqual(code, 0)
                    self.assertTrue(report["passed"])
                    row = report["cases"][case]
                    self.assertEqual(row["verdict"], "passed")
                    self.assertEqual(row["fps"], 129)
                    self.assertEqual(row["reference_fps"], baseline)

    def test_missing_reference_file_leaves_all_valid_selected_cases_unverified(self):
        observations = {case: case_observations(case, 100.0) for case in NATIVE_CASES}
        code, report, _ = self.run_worker(["test", "fps", "floppy_fps", "all"], "all", observations, None)
        self.assertEqual(code, 1)
        self.assertFalse(report["passed"])
        self.assertEqual(tuple(report["cases"]), NATIVE_CASES)
        for row in report["cases"].values():
            self.assertEqual(row["fps"], 100.0)
            self.assertEqual(row["verdict"], "unverified")
            self.assertNotIn("reference_fps", row)

    def test_one_idle_failure_or_missing_entry_fails_legacy_engine_scope(self):
        idle = "FL-FPS-09"
        for rate, missing, expected in ((94.75, False, "failed"), (100.0, True, "unverified")):
            with self.subTest(verdict=expected):
                observations = {case: case_observations(case, rate if case == idle else 100.0)
                                for case in COMMIT_CASES}
                references = {case: {"reference_fps": 100.0, "compatibility": compatibility(case)}
                              for case in COMMIT_CASES if not (missing and case == idle)}
                code, report, _ = self.run_worker(None, "commit", observations, references)
                self.assertEqual(code, 1)
                self.assertFalse(report["passed"])
                self.assertEqual(tuple(report["cases"]), COMMIT_CASES)
                self.assertEqual(report["cases"][idle]["fps"], rate)
                self.assertEqual(report["cases"][idle].get("reference_fps"), None if missing else 100.0)
                for case, row in report["cases"].items():
                    self.assertEqual(row["verdict"], expected if case == idle else "passed")

    def test_idle_state_and_game_playback_limit_fail_before_comparison(self):
        for case, rate, boundary, reason in (
            ("FL-FPS-09", 100.0, "state_at_start", "Incorrect DF0 state at state_at_start"),
            ("FL-FPS-09", 100.0, "state_at_end", "Incorrect DF0 state at state_at_end"),
            ("FL-FPS-02", 190.0, None, "too close to the 4× PAL playback limit"),
        ):
            with self.subTest(case=case, boundary=boundary):
                raw = case_observations(case, rate)
                if boundary is not None:
                    raw[boundary]["motor_on"] = True
                references = {case: {"reference_fps": rate, "compatibility": compatibility(case)}}
                command = ["test", "fps", case, "all", "--platform", "native"]
                code, report, _ = self.run_worker(command, case, {case: raw}, references)
                self.assertEqual(code, 1)
                self.assertFalse(report["passed"])
                row = report["cases"][case]
                self.assertEqual(row["verdict"], "failed")
                self.assertIn(reason, row["reason"])
                self.assertEqual(row["observations"]["sample"]["fps"], rate)
                self.assertNotIn("reference_fps", row)

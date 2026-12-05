"""Verify that pilot acquisition preserves work counts and failed observations."""

import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import component_performance as pilot


class ComponentAcquisitionTests(unittest.TestCase):
    def test_cli_measures_with_automatic_build_metadata(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "session"
            binary = Path(directory) / "benchmark"
            profile = {"opt_level": "3"}
            case = "cpu/rle_roundtrip"
            options = ["--case", case, "--minimum-ms", "50", "--series", "3", "--output", str(output)]
            with (
                patch.object(pilot, "checked_output", side_effect=["revision", "", "compiler-version"]),
                patch.object(pilot, "build_target", return_value=(binary, profile)) as build,
                patch.object(pilot, "sha256", side_effect=["config-digest", "executable-digest"]),
                patch.object(pilot, "measure_case", return_value={"status": "ok"}) as measure,
                patch.dict(os.environ, {"CARGO_BUILD_RUSTFLAGS": "-C opt-level=3"}, clear=True),
                redirect_stdout(io.StringIO()),
            ):
                self.assertEqual(pilot.main(options), 0)

            build.assert_called_once_with("test_runner", "bench_instructions")
            measure.assert_called_once_with(binary, case, 50, 3, output)
            [attempt] = json.loads((output / "attempts.json").read_bytes())["cases"][case]
            self.assertEqual(attempt["environment"], {
                "rustc": "compiler-version",
                "cargo_profile": "bench",
                "cargo_config_sha256": "config-digest",
                "local_build_overrides_present": True,
                "profile": profile,
            })
            self.assertEqual((attempt["base_revision"], attempt["working_changes"]), ("revision", False))
            self.assertEqual(attempt["build"]["executable_sha256"], "executable-digest")

    def test_artifact_directory_does_not_change_build_compatibility(self):
        with patch.dict(os.environ, {"CARGO_TARGET_DIR": "new-output"}, clear=True):
            self.assertFalse(pilot.build_overrides_present())
        with patch.dict(os.environ, {"CARGO_BUILD_RUSTFLAGS": "-C opt-level=2"}, clear=True):
            self.assertTrue(pilot.build_overrides_present())

    def test_repeated_measurements_keep_separate_reports_below_the_same_parent(self):
        case = "cpu/rle_roundtrip"
        with tempfile.TemporaryDirectory() as directory:
            parent = (Path(directory) / "shared results").resolve()
            options = ["--case", case, "--minimum-ms", "50", "--series", "3", "--results-parent", str(parent)]
            with (
                patch.object(pilot, "checked_output", side_effect=["revision", "", "compiler-version"] * 2),
                patch.object(pilot, "build_target", return_value=(Path("benchmark"), {"opt_level": "3"})),
                patch.object(pilot, "sha256", return_value="digest"),
                patch.object(pilot, "measure_case", side_effect=[{"status": "ok"}, {"status": "incorrect"}]) as measure,
                redirect_stdout(io.StringIO()) as output,
            ):
                self.assertEqual(pilot.main(options), 0)
                first = measure.call_args.args[-1] / "attempts.json"
                first_report = first.read_bytes()
                self.assertEqual(pilot.main(options), 1)
                second = measure.call_args.args[-1] / "attempts.json"

            self.assertNotEqual(first, second)
            self.assertEqual(set(parent.iterdir()), {first.parent, second.parent})
            self.assertEqual(first.read_bytes(), first_report)
            self.assertEqual(json.loads(second.read_bytes())["cases"][case][0]["status"], "incorrect")
            self.assertIn(str(first), output.getvalue())
            self.assertIn(str(second), output.getvalue())

    def test_cpu_uses_complete_round_trips_and_preserves_instruction_and_clock_counts(self):
        case_id = "cpu/rle_roundtrip"
        raw = {
            "schema_version": 2,
            "case_id": case_id,
            "protocol": "cpu-rle-roundtrip-v1",
            "duration_ms": 50,
            "series": 1,
            "unit": "block round trip",
            "fixture": {"input_sha256": "input", "image_sha256": "image"},
            "result": {
                "units_per_run": 1,
                "instructions_per_run": 200,
                "clocks_per_run": 600,
                "samples": [{"elapsed_ns": 20000, "runs": 2}],
            },
        }
        attempt = pilot.cpu_attempt(raw, case_id, 50, 1)
        self.assertEqual(attempt["workload"]["expected_units"], 1)
        self.assertEqual(attempt["workload"]["instructions_per_batch"], 200)
        self.assertEqual(attempt["workload"]["clocks_per_batch"], 600)
        self.assertEqual(attempt["workload"]["fixture"], raw["fixture"])
        self.assertEqual(attempt["samples"], [{"elapsed_ns": 20000, "batches": 2, "units": 2}])
        raw["result"]["units_per_run"] = 2
        with self.assertRaisesRegex(ValueError, "different work unit"):
            pilot.cpu_attempt(raw, case_id, 50, 1)

    def test_agnus_uses_observed_work_and_rejects_another_case(self):
        raw = {
            "schema_version": 1,
            "protocol": "agnus-component-v1",
            "min_ms": 50,
            "series": 1,
            "cases": [{
                "id": "BLT-01",
                "unit": "destination word",
                "fixture_id": "test fixture",
                "expected_per_batch": {"units": 8, "reads": 0, "writes": 8},
                "samples": [{"elapsed_ns": 25000, "batches": 3, "observed": {"units": 23}}],
            }],
        }
        attempt = pilot.component_attempt(raw, "BLT-01", 50, 1)
        self.assertEqual(attempt["workload"]["expected_units"], 8)
        self.assertEqual(attempt["samples"][0]["units"], 23)
        with self.assertRaisesRegex(ValueError, "different case or protocol"):
            pilot.component_attempt(raw, "COP-01", 50, 1)

    def test_guest_failure_and_unavailable_runner_keep_their_reasons(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            for exit_code, expected in ((3, "incorrect"), (1, "unverified")):
                with self.subTest(exit_code=exit_code):
                    result = subprocess.CompletedProcess([], exit_code, "", "runner observation")
                    with patch.object(pilot, "command", return_value=result):
                        attempt = pilot.measure_case(Path("runner"), "COP-01", 50, 1, path)
                    self.assertEqual(attempt["status"], expected)
                    self.assertEqual(attempt["reason"], "runner observation")
                    self.assertFalse(list(path.iterdir()))


if __name__ == "__main__":
    unittest.main()

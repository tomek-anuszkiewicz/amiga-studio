"""Exercise component benchmark selection without running timed workloads."""

import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import component_performance as performance
import verify
from cli import parse_args
from commands import select_phases


PREFIX = ["runner", "bench", "components"]
MEASURE = [sys.executable, "tools/verify/component_performance.py"]
GATE = [sys.executable, "tools/verify/component_performance_gate.py"]
COMPARE = [sys.executable, "tools/verify/component_performance_compare.py"]
CPU = "cpu/rle_roundtrip"


def command(words, results=None):
    _, args = parse_args([*PREFIX, *words])
    [(_, [(_, argv, overrides)])] = select_phases(args, results_dir=results)
    if overrides:
        raise AssertionError(f"Unexpected environment overrides: {overrides}")
    return argv


class ComponentCliTests(unittest.TestCase):
    def test_incomplete_or_inexact_selections_do_not_launch_a_benchmark(self):
        cases = (
            (["case", "BLT-04"], "Unknown component benchmark case"),
            (["case", "blt-01"], "Unknown component benchmark case"),
            (["component", "paula"], "Unknown benchmark component"),
            (["component"], "requires a value"),
            (["all", "case", "BLT-01"], "Unknown or repeated selector"),
            (["case", "BLT-01", "duration-ms", "0"], "must be a positive integer"),
            (["series", "1.5"], "must be a positive integer"),
            (["series", "1", "series", "2"], "Unknown or repeated selector"),
            (["check", "case", CPU], "check \\[reference FILE"),
            (["check", "reference", "test.json", "case", CPU, "case", CPU], "distinct"),
            (["compare", "attempts", "attempts.json"], "compare reference FILE"),
        )
        for words, reason in cases:
            with self.subTest(words=words), self.assertRaisesRegex(ValueError, reason):
                command(words)

    def test_diagnostic_defaults_and_explicit_timing_reach_the_measurement_tool(self):
        self.assertEqual(command([]), [*MEASURE, "--minimum-ms", "100", "--series", "3"])
        self.assertEqual(command(["all"]), command([]))
        self.assertEqual(command(["case", "BLT-04-exclusive", "series", "2", "duration-ms", "17"]),
                         [*MEASURE, "--case", "BLT-04-exclusive", "--minimum-ms", "17", "--series", "2"])

    def test_component_selection_passes_every_exact_case_in_its_owning_target(self):
        examples = {
            "cpu": (1, CPU),
            "agnus": (10, "COP-01"),
            "machine_loop": (30, "CIA-01-cascade"),
            "denise": (12, "FRM-01-interlaced-exchange"),
        }
        for component, (count, example) in examples.items():
            with self.subTest(component=component):
                argv = command(["component", component])
                case_ids = [argv[index + 1] for index, value in enumerate(argv) if value == "--case"]
                target, _ = performance.COMPONENTS[component]
                self.assertIn(example, case_ids)
                self.assertEqual(len(case_ids), count)
                self.assertEqual(set(case_ids), {case for case, owner in performance.CASES.items() if owner == target})

    def test_inventory_lists_each_accepted_case_without_measuring_and_has_visible_stdout(self):
        self.assertEqual(command(["inventory"]), [*MEASURE, "--inventory"])
        _, args = parse_args([*PREFIX, "inventory"])
        self.assertEqual(args.log_level, "full")
        with patch.object(performance, "measure") as measure, redirect_stdout(io.StringIO()) as output:
            self.assertEqual(performance.main(["--inventory"]), 0)
        measure.assert_not_called()
        lines = output.getvalue().splitlines()
        self.assertEqual([line for line in lines if not line.startswith("  ")],
                         ["cpu", "agnus", "machine_loop", "denise"])
        self.assertCountEqual([line.strip() for line in lines if line.startswith("  ")], performance.CASES.keys())

    def test_focused_check_keeps_the_historical_cpu_reference_and_report_parent(self):
        results = Path("a results folder")
        self.assertEqual(command(["check"], results),
                         [*GATE, "--reference", "benchmarks/component_performance_reference.json", "--case", CPU,
                          "--results-parent", str(results / "component-performance")])

    def test_final_calibration_preview_supports_an_exact_component_case_without_writing(self):
        prefix = ["runner", "bench", "final-performance"]
        with tempfile.TemporaryDirectory() as directory:
            results = Path(directory) / "calibration"
            with (patch.object(verify, "execute_command") as execute,
                  patch.object(verify, "run_reported") as archive, redirect_stdout(io.StringIO()) as output):
                self.assertEqual(verify.main([*prefix, "case", "MEM-01-stride", "--results-dir", str(results),
                                              "--plan"]), 0)
            execute.assert_not_called()
            archive.assert_not_called()
            self.assertFalse(results.exists())
            self.assertIn("Calibration: MEM-01-stride (native, machine_loop)", output.getvalue())
            self.assertNotIn("CIA-01-cascade", output.getvalue())

    def test_custom_check_uses_explicit_cases_or_the_chosen_reference_only(self):
        with tempfile.TemporaryDirectory() as directory:
            reference = Path(directory) / "custom reference.json"
            options = ["check", "reference", str(reference)]
            reference.write_text(json.dumps({"schema_version": 1, "cases": {"BLT-02": {}, "COP-01": {}}}),
                                 encoding="utf-8")
            before = reference.read_bytes()
            self.assertEqual(command(options),
                             [*GATE, "--reference", str(reference), "--case", "BLT-02", "--case", "COP-01"])
            self.assertEqual(command([*options, "case", "COP-01", "case", "BLT-02"]),
                             [*GATE, "--reference", str(reference), "--case", "COP-01", "--case", "BLT-02"])
            self.assertEqual(reference.read_bytes(), before)
            reference.write_text(json.dumps({"schema_version": 1, "cases": {"not/a/case": {}}}), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Unknown component benchmark case: not/a/case"):
                command(options)

    def test_plan_passes_reusable_measurement_parent_and_never_runs_or_writes_outputs(self):
        with tempfile.TemporaryDirectory() as directory:
            results = Path(directory) / "results"
            report = Path(directory) / "comparison report.json"
            compare = ["compare", "reference", "moved reference.json", "attempts", "saved attempts.json"]
            options = ([], ["case", CPU], ["check"], [*compare, "report", str(report)])
            self.assertEqual(command(compare),
                             [*COMPARE, "--reference", "moved reference.json", "--attempts", "saved attempts.json"])
            for words in options:
                with (self.subTest(words=words), patch.object(verify, "execute_command") as execute,
                      patch.object(verify, "run_reported") as archive, redirect_stdout(io.StringIO()) as output):
                    self.assertEqual(verify.main([*PREFIX, *words, "--results-dir", str(results), "--plan"]), 0)
                execute.assert_not_called()
                archive.assert_not_called()
                self.assertFalse(results.exists())
                self.assertFalse(report.exists())
                preview = output.getvalue()
                if words[:1] == ["compare"]:
                    self.assertIn(f'--report "{report}"', preview)
                else:
                    self.assertIn("--results-parent", preview)
                    self.assertIn(str(results / "component-performance"), preview)


if __name__ == "__main__":
    unittest.main()

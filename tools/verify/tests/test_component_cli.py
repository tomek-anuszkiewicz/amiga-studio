"""Component selection and report routing without waiting for timed workloads."""

import contextlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import component_performance
import verify

PREFIX = ["bench", "components"]


class ComponentCliTests(unittest.TestCase):
    def test_inventory_lists_all_exact_case_ids_and_execution_platform(self):
        with contextlib.redirect_stdout(io.StringIO()) as output, \
             patch.object(verify, "run_performance") as measure:
            self.assertEqual(verify.main([*PREFIX, "inventory"]), 0)
        measure.assert_not_called()
        rows = output.getvalue().splitlines()
        self.assertEqual({row.split()[0] for row in rows}, set(component_performance.CASES))
        self.assertEqual(len(rows), 53)
        self.assertTrue(all("(native, " in row and row.partition(") ")[2] for row in rows))

    def test_inventory_and_selection_filter_to_the_owning_group(self):
        cases = {
            "cpu": (1, "cpu/rle_roundtrip"),
            "agnus": (10, "COP-01"),
            "machine_loop": (30, "CIA-01-cascade"),
            "denise": (12, "FRM-01-interlaced-exchange"),
        }
        for group, (count, example) in cases.items():
            with self.subTest(group=group), contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(verify.main([*PREFIX, "inventory", "group", group]), 0)
            inventory = output.getvalue().splitlines()
            self.assertEqual(len(inventory), count)
            self.assertIn(example, [line.split()[0] for line in inventory])
            with patch.object(verify, "run_performance", return_value=0) as measure:
                self.assertEqual(verify.main([*PREFIX, "measure", "group", group]), 0)
            self.assertEqual([case.id for case in measure.call_args.args[1]], [line.split()[0] for line in inventory])
            self.assertTrue(measure.call_args.kwargs["calibration"])

    def test_check_selects_the_same_batch_protocol_and_returns_its_status(self):
        with tempfile.TemporaryDirectory() as temporary, \
             patch.object(verify, "run_performance", return_value=1) as run:
            results = Path(temporary) / "checked results"
            self.assertEqual(verify.main([*PREFIX, "check", "case", "CIA-01-cascade",
                                          "--results-dir", str(results)]), 1)
            self.assertEqual(run.call_args.args[0], results.resolve())
        case, = run.call_args.args[1]
        self.assertEqual((case.id, case.backend, case.group), ("CIA-01-cascade", "component", "machine_loop"))
        self.assertFalse(run.call_args.kwargs["calibration"])

    def test_plan_and_invalid_selections_do_not_measure_or_write(self):
        bad_forms = (
            ["measure", "case", "BLT-04"],
            ["check", "case", "blt-01"],
            ["measure", "group", "paula"],
            ["inventory", "group"],
            ["check", "case", "BLT-01", "duration-ms", "5"],
            ["compare", "saved", "extra"],
        )
        with tempfile.TemporaryDirectory() as temporary, \
             patch.object(verify, "run_performance") as run:
            results = Path(temporary) / "planned results"
            with contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(verify.main([*PREFIX, "measure", "case", "MEM-01-stride",
                                              "--results-dir", str(results), "--plan"]), 0)
            self.assertIn("Calibration: MEM-01-stride (native, machine_loop)", output.getvalue())
            self.assertNotIn("CIA-01-cascade", output.getvalue())
            for words in bad_forms:
                with self.subTest(words=words), contextlib.redirect_stderr(io.StringIO()), \
                     self.assertRaises(SystemExit) as error:
                    verify.main([*PREFIX, *words, "--results-dir", str(results), "--plan"])
                self.assertEqual(error.exception.code, 2)
            run.assert_not_called()
            self.assertFalse(results.exists())

    def test_comparison_reads_the_selected_run_and_does_not_time(self):
        with contextlib.redirect_stdout(io.StringIO()) as output, \
             patch("component_performance_peak.compare_run",
                   return_value={"status": "failed", "cases": []}) as compare, \
             patch.object(verify, "run_performance") as run:
            self.assertEqual(verify.main([*PREFIX, "compare", "saved measurements"]), 1)
        compare.assert_called_once_with(Path("saved measurements"))
        run.assert_not_called()
        self.assertIn('"status": "failed"', output.getvalue())


if __name__ == "__main__":
    unittest.main()

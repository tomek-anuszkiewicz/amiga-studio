"""Check benchmark anomaly reports and current-snapshot publication."""

import hashlib
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import benchmark_anomalies as anomalies


class BenchmarkAnomalyTests(unittest.TestCase):
    def test_baseline_comparison_keeps_incompatible_and_disturbed_cases_explicit(self):
        def row(case_id, ns, fingerprint="same", disturbed=False):
            return {"case_id": case_id, "ns_per_target": ns, "target_count": 100000,
                    "cpu_clocks": 800000, "fingerprint": fingerprint, "disturbed": disturbed}

        baseline = {"source_run": "old", "host": {"processor": "same"},
                    "settings": {"series": 3},
                    "rows": [row("stable", 20), row("slower", 20), row("faster", 20), row("changed", 20),
                             row("noisy", 20), row("removed", 20)]}
        current = {"source_run": "new", "host": baseline["host"],
                   "settings": baseline["settings"],
                   "rows": [row("stable", 20), row("slower", 22), row("faster", 18),
                            row("changed", 30, "different"), row("noisy", 30, disturbed=True),
                            row("added", 20)]}
        result = anomalies.compare_baseline(baseline, current)
        cases = {entry["case_id"]: entry for entry in result["cases"]}
        self.assertAlmostEqual(cases["slower"]["change_percent"], 10)
        self.assertTrue(cases["slower"]["flagged"])
        self.assertFalse(cases["stable"]["flagged"])
        self.assertFalse(cases["faster"]["flagged"])
        self.assertEqual(cases["changed"]["status"], "incompatible workload")
        self.assertEqual(cases["noisy"]["status"], "disturbed measurement")
        self.assertEqual(cases["removed"]["status"], "missing case")
        self.assertEqual(cases["added"]["status"], "new case")
        focused = anomalies.compare_baseline(baseline,
                                             dict(current, rows=current["rows"][:2]),
                                             ["stable", "slower"])
        self.assertEqual({entry["case_id"] for entry in focused["cases"]},
                         {"stable", "slower"})

    def test_related_cases_detect_mode_shift_and_skip_mismatched_clocks(self):
        rows = []
        for mode, add_ns, sub_ns, clocks in (("d1_d0", 20, 20, 800000),
                                             ("indirect", 30, 30, 1200000),
                                             ("predecrement", 40, 40, 1400000),
                                             ("indexed", 65, 40, 1600000)):
            for family, ns in (("add", add_ns), ("sub", sub_ns)):
                rows.append({"case_id": f"{family}/{family}_w_{mode}",
                             "ns_per_target": ns, "target_count": 100000,
                             "cpu_clocks": clocks, "disturbed": False})
        rows.append({"case_id": "add/add_w_displacement", "ns_per_target": 35,
                     "target_count": 100000, "cpu_clocks": 1200000, "disturbed": False})
        rows.append({"case_id": "sub/sub_w_displacement", "ns_per_target": 35,
                     "target_count": 100000, "cpu_clocks": 1400000, "disturbed": False})
        result = anomalies.compare_related(rows)
        self.assertEqual(len(result["peer_comparisons"]), 4)
        self.assertEqual(len(result["mode_profiles"]), 1)
        self.assertEqual(sum(row["flagged"] for row in result["mode_profiles"][0]["forms"]), 1)
        self.assertEqual(result["skipped"]["different target count or CPU clocks"], 1)
        profile = result["mode_profiles"][0]
        self.assertEqual(profile["direction"], "source")
        self.assertEqual(profile["form_count"], 3)
        self.assertAlmostEqual(profile["left_mean_ns_per_target"], 45)
        self.assertAlmostEqual(profile["right_mean_ns_per_target"], 110 / 3)
        self.assertEqual(sum(row["form_count"] for row in result["mode_profiles"]) +
                         len(result["other_pairs"]), len(result["peer_comparisons"]))
        indexed = next(row for row in profile["forms"] if row["mode"] == "indexed")
        self.assertAlmostEqual(indexed["average_mode_effect_ns"], 35 / 3)
        self.assertTrue(indexed["flagged"])
        report = "\n".join(anomalies.report_lines(
            {"baseline": "old", "current": "new", "cases": [], "status_counts": {}}, result))
        self.assertIn("| Case | Compared with | Times ns/target |", report)
        self.assertIn("`add/add_w_indexed`", report)
        self.assertNotIn("`add/add_w_indirect`", report)

    def test_a7_report_compares_only_matching_program_shapes_and_clocks(self):
        rows = []
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for case_id, source, ns, clocks in (
                ("add/add_w_postincrement", "add.w (a1)+,d5\nmove.l d7,d0", 20, 800000),
                ("add/add_w_a7_postincrement_d0", "add.w (a7)+,d0\nmove.l d7,d1", 25, 800000),
                ("add/add_w_a7_predecrement_d0", "add.w -(a7),d0\nmove.l d7,d1", 40, 800000),
                ("add/add_l_a7_postincrement_d0", "add.l (a7)+,d0\nmove.l d7,d1", 30, 1200000),
            ):
                path = root / case_id
                path.mkdir(parents=True)
                (path / "program.s").write_text(source, encoding="utf-8")
                rows.append({"case_id": case_id, "ns_per_target": ns,
                             "target_count": 100000, "cpu_clocks": clocks,
                             "disturbed": False})
            comparison = anomalies.compare_a7(rows, root)
        self.assertEqual(comparison["a7_case_count"], 3)
        self.assertEqual(len(comparison["comparisons"]), 1)
        self.assertEqual(comparison["comparisons"][0]["ordinary_cases"],
                         ["add/add_w_postincrement"])
        self.assertAlmostEqual(comparison["comparisons"][0]["difference_percent"], 25)

    def test_logical_peer_comparison_skips_different_program_shapes(self):
        rows = []
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for family, mode, source in (
                ("and", "indirect", "and.w (a1),d0\nmove.l d7,d1"),
                ("or", "indirect", "or.w (a2),d3\nmove.l d7,d4"),
                ("and", "indexed", "and.w 2(a1,d0.w),d2\nmove.l d7,d1"),
                ("or", "indexed", "or.w 2(a2,d0.w),d2\nmove.l d7,d1\nmove.l d7,d1"),
            ):
                case_id = f"{family}/{family}_w_{mode}"
                path = root / case_id
                path.mkdir(parents=True)
                (path / "program.s").write_text(source, encoding="utf-8")
                rows.append({"case_id": case_id, "ns_per_target": 30,
                             "target_count": 100000, "cpu_clocks": 800000,
                             "disturbed": False})
            related = anomalies.compare_related(rows, root)
        self.assertEqual(len(related["peer_comparisons"]), 1)
        self.assertEqual(related["peer_comparisons"][0]["family_pair"], "and/or")
        self.assertEqual(related["skipped"]["different program shape"], 1)

    def test_current_snapshot_cannot_be_replaced_by_older_run(self):
        row = {"case_id": "add/add_w_d1_d0", "ns_per_target": 20,
               "target_count": 100000, "cpu_clocks": 800000,
               "fingerprint": "fingerprint", "disturbed": False}
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "m68k_benchmark_current.json"
            snapshot = {"schema_version": 3, "kind": "handwritten_m68000",
                        "source_run": "002", "case_count": 1,
                        "aggregate_csv_sha256": "", "rows": [row]}
            csv_data = anomalies.csv_bytes([row])
            snapshot["aggregate_csv_sha256"] = hashlib.sha256(csv_data).hexdigest()
            self.assertTrue(anomalies.publish_current(path, snapshot, csv_data))
            older = dict(snapshot, source_run="001")
            self.assertFalse(anomalies.publish_current(path, older, csv_data))
            self.assertEqual(anomalies.load_snapshot(path)["source_run"], "002")

if __name__ == "__main__":
    unittest.main()

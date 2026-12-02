"""Check source-level coverage assembled from independent program exports."""

import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from coverage_merge import merge_reports
from coverage_report import uncovered_spans


def function(name, count, *regions, filename="lib.rs"):
    return {"name": name, "count": count, "filenames": [filename],
            "branches": [], "mcdc_records": [], "regions": [[*region, 0, 0, 0] for region in regions]}


def write_export(path, functions, filenames=("lib.rs",)):
    document = {"type": "llvm.coverage.json.export", "version": "3.1.0", "data": [{
        "files": [{"filename": filename} for filename in filenames], "functions": functions}]}
    path.write_text(json.dumps(document), encoding="utf-8")
    return path


class CoverageMergeTests(unittest.TestCase):
    def test_coverage_counts_regions_and_gaps_are_independent_of_program_order(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            first = write_export(root / "first.json", [
                function("choose", 1, (4, 1, 4, 37, 1), (4, 12, 4, 19, 1), (4, 23, 4, 30, 0), (4, 32, 4, 36, 0)),
                function("unused", 0, (6, 1, 6, 15, 0)),
                function("generic<u8>", 1, (8, 1, 9, 8, 1)),
                function("ignored test", 1, (1, 1, 1, 10, 1), filename="tests.rs"),
            ])
            second = write_export(root / "second.json", [
                function("choose", 1, (4, 1, 4, 37, 1), (4, 12, 4, 19, 0), (4, 23, 4, 30, 1), (4, 32, 4, 36, 0)),
                function("unused", 0, (6, 1, 6, 15, 0)),
                function("generic<u8>", 0, (8, 1, 9, 8, 0)),
                function("generic<u16>", 0, (8, 1, 9, 8, 0)),
                function("other", 3, (20, 1, 20, 11, 3), filename="other.rs"),
            ], filenames=("lib.rs", "other.rs"))
            for name, inputs in (("forward.json", [first, second]), ("reverse.json", [second, first])):
                merge_reports(inputs, root / name)
            forward = (root / "forward.json").read_bytes()
            self.assertEqual(forward, (root / "reverse.json").read_bytes())
            entry = json.loads(forward)["data"][0]
            self.assertEqual({item["name"]: item["count"] for item in entry["functions"]},
                             {"choose": 2, "unused": 0, "generic<u8>": 1, "generic<u16>": 0, "other": 3})
            choose = next(item for item in entry["functions"] if item["name"] == "choose")
            self.assertEqual([region[4] for region in choose["regions"]], [2, 1, 1, 0])
            library, other = entry["files"]
            self.assertEqual([library["filename"], other["filename"]], ["lib.rs", "other.rs"])
            self.assertEqual(uncovered_spans(library["segments"]), [((4, 32), (4, 36)), ((6, 1), (6, 15))])
            self.assertEqual({key: (metric["covered"], metric["count"])
                              for key, metric in library["summary"].items()}, {
                "lines": (3, 4), "functions": (2, 3), "instantiations": (2, 4),
                "regions": (4, 6), "branches": (0, 0), "mcdc": (0, 0),
            })
            self.assertEqual({key: (metric["covered"], metric["count"])
                              for key, metric in entry["totals"].items()}, {
                "lines": (4, 5), "functions": (3, 4), "instantiations": (3, 5),
                "regions": (5, 7), "branches": (0, 0), "mcdc": (0, 0),
            })

    def test_conflicting_mapping_fails_before_writing_a_report_even_if_one_count_is_zero(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            first = write_export(root / "first.json", [function("shared", 1, (4, 1, 4, 11, 1))])
            second = write_export(root / "second.json", [function("shared", 0, (4, 1, 4, 12, 0))])
            destination = root / "coverage.json"
            with self.assertRaisesRegex(ValueError, "Conflicting coverage mappings for shared"):
                merge_reports([first, second], destination)
            self.assertFalse(destination.exists())

    def test_saturated_llvm_count_remains_saturated_in_merged_regions_and_segments(self):
        saturated = (1 << 63) - 1
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            first = write_export(root / "first.json", [function("shared", 1, (4, 1, 4, 11, saturated))])
            second = write_export(root / "second.json", [
                function("shared", 2, (4, 1, 4, 11, 2)),
                function("other instance", 3, (4, 1, 4, 11, 3)),
            ])
            output = root / "coverage.json"
            merge_reports([first, second], output)
            entry = json.loads(output.read_bytes())["data"][0]
            shared = next(item for item in entry["functions"] if item["name"] == "shared")
            self.assertEqual(shared["count"], 3)
            self.assertEqual(shared["regions"][0][4], saturated)
            self.assertEqual(entry["files"][0]["segments"], [
                [4, 1, saturated, True, True, False], [4, 11, 0, False, False, False],
            ])

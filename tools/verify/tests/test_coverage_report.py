"""Coverage summaries identify the executed test scope and reject stale data."""
import contextlib
from datetime import datetime
import io
import json
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.artifacts.tests.test_verification_case_report import init_repository

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import coverage_report
import coverage_run
import verify
from cli import parse_args
from commands import select_coverage_commands
from tools.verify.tests.coverage_fixtures import REPORTS, llvm_document, scope, write_json


class CoverageReportTests(unittest.TestCase):
    def test_summary_records_selected_packages_without_claiming_workspace_coverage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            run = root / ".agent/tmp/coverage/run-selected"
            run.mkdir(parents=True)
            report = run / "summary.json"
            source = root / "crates/gui/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text("fixture", encoding="utf-8")
            unselected = root / "crates/unselected/src/lib.rs"
            unselected.parent.mkdir(parents=True)
            unselected.write_text("fixture", encoding="utf-8")
            export = run / coverage_run.RAW_REPORT
            original = llvm_document([source, unselected, root / "crates/retired/src/lib.rs",
                                      source.parent / "deleted.rs"])
            write_json(export, original)
            expected_scope = scope(root, ("gui", "cpu"))
            write_json(run / coverage_run.SCOPE, expected_scope)
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {
                     root / "crates/gui": "gui", root / "crates/cpu": "cpu",
                     root / "crates/unselected": "unselected"})), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(coverage_report.main([
                    "--run-dir", str(run), "--package", "gui", "--package", "cpu"]), 0, output.getvalue())
            summary = json.loads(report.read_text(encoding="utf-8"))
            self.assertEqual(summary["verification_scope"], expected_scope)
            self.assertEqual(len(summary["data"][0]["files"]), 1)
            self.assertIn("Excluded 3", output.getvalue())
            self.assertIn("75.00% (3/4)", output.getvalue())
            for name in REPORTS:
                self.assertIn(str(run / name), output.getvalue())
            self.assertEqual(json.loads(export.read_text(encoding="utf-8")), original)
            scoped = json.loads((run / "coverage.json").read_text(encoding="utf-8"))["data"][0]
            self.assertEqual(len(scoped["functions"]), 1)
            self.assertEqual(scoped["functions"][0]["filenames"], [str(source)])
            self.assertIn("segments", scoped["files"][0])
            gaps = report.with_name("gaps.md").read_text(encoding="utf-8")
            self.assertIn("crates/gui/src/lib.rs", gaps)
            self.assertIn("10:1-10:8", gaps)
            self.assertIn("Function entries: 10:1", gaps)
            self.assertNotIn("unselected", gaps)
            self.assertNotIn("retired", gaps)
            self.assertIn("Scope: selected packages only.", gaps)
            self.assertIn("Build target: `fixture-target`", gaps)

    def test_saved_legacy_scope_does_not_repeat_an_ambiguous_triple_without_an_inventory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            source = root / "crates/cpu/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.touch()
            initial = scope(root, ("cpu",))
            initial.pop("compilation_target")
            initial["target_triple"] = "fixture-private-host"
            metadata = root / coverage_run.SCOPE
            write_json(metadata, initial)
            write_json(root / coverage_run.RAW_REPORT, llvm_document([source]))
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {root / "crates/cpu": "cpu"})), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(coverage_report.main(["--run-dir", str(root), "--saved-scope"]), 0,
                                 output.getvalue())
            for name in REPORTS:
                self.assertNotIn("fixture-private-host", (root / name).read_text(encoding="utf-8"))
            self.assertIn("unreported in the saved scope", (root / "gaps.md").read_text(encoding="utf-8"))
            self.assertEqual(json.loads(metadata.read_text(encoding="utf-8")), initial)

    def test_missing_export_does_not_consume_earlier_coverage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            coverage = root / ".agent/tmp/coverage"
            earlier, current = (coverage / name for name in ("run-earlier", "run-current"))
            earlier.mkdir(parents=True)
            current.mkdir()
            source = root / "crates/gui/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.touch()
            for folder in (earlier, coverage):
                write_json(folder / coverage_run.RAW_REPORT, llvm_document([source]))
            write_json(current / coverage_run.SCOPE, scope(root, ("gui",)))
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {source.parents[1]: "gui"})), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(coverage_report.main(["--run-dir", str(current), "--package", "gui"]), 1)
            self.assertIn(f"{str(current / coverage_run.RAW_REPORT)!r}", output.getvalue())
            self.assertFalse(any((current / name).exists() for name in REPORTS))
            for folder in (earlier, coverage):
                self.assertEqual(json.loads((folder / coverage_run.RAW_REPORT).read_text(encoding="utf-8")),
                                 llvm_document([source]))

    def test_zero_count_spans_keep_partial_lines_and_skip_unmapped_or_gap_regions(self):
        segments = [[10, 1, 4, True, True, False],
                    [10, 9, 0, True, True, False],
                    [10, 12, 0, True, False, False],
                    [10, 16, 4, True, False, False],
                    [11, 1, 0, False, False, False],
                    [12, 1, 0, True, False, True],
                    [13, 1, 0, True, True, False],
                    [14, 1, 0, False, False, False]]
        self.assertEqual(coverage_report.uncovered_spans(segments),
                         [((10, 9), (10, 16)), ((13, 1), (14, 1))])

    def test_function_entries_combine_executed_and_unexecuted_instantiations(self):
        root = Path.cwd().resolve()
        filename = str(root / "example.rs")
        summary = {name: {"count": 2, "covered": 1} for name in ("lines", "functions", "regions")}
        functions = [{"name": name, "filenames": [filename], "count": count,
                      "regions": [[line, 1, line, 8, count, 0, 0, 0]]}
                     for name, count, line in (("generic_u8", 0, 10), ("generic_u16", 4, 10), ("unused", 0, 20))]
        document = {"verification_scope": scope(root, ("example",)),
                    "data": [{"files": [{"filename": filename, "summary": summary, "segments": []}],
                              "functions": functions}]}
        report = coverage_report.render_gaps(document, root)
        self.assertIn("Function entries: 20:1", report)
        self.assertNotIn("Function entries: 10:1", report)
        self.assertIn("Zero-count function-instance regions: 10:1-10:8, 20:1-20:8", report)
        self.assertIn("selected packages only", report)

    def test_summary_only_export_is_rejected_instead_of_claiming_no_gaps(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            run = root / ".agent/tmp/coverage/run-incomplete"
            run.mkdir(parents=True)
            write_json(run / coverage_run.RAW_REPORT, {"data": [{"files": []}]})
            write_json(run / coverage_run.SCOPE, scope(root, ("gui",), workspace=True))
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {root / "crates/gui": "gui"})), \
                 contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(coverage_report.main(["--run-dir", str(run)]), 1)
            self.assertFalse(any((run / name).exists() for name in REPORTS))

    def test_report_rejects_a_scope_that_does_not_match_the_requested_package(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            run = root / ".agent/tmp/coverage/run-wrong-scope"
            run.mkdir(parents=True)
            source = root / "crates/gui/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.touch()
            write_json(run / coverage_run.RAW_REPORT, llvm_document([source]))
            write_json(run / coverage_run.SCOPE, scope(root, ("cpu",)))
            packages = {source.parents[1]: "gui", root / "crates/cpu": "cpu"}
            with patch.object(coverage_report, "__file__", str(root / "tools/verify/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], packages)), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                code = coverage_report.main(["--run-dir", str(run), "--package", "gui"])
            self.assertEqual(code, 1, output.getvalue())
            self.assertIn("does not match the requested test packages", output.getvalue())
            self.assertFalse(any((run / name).exists() for name in REPORTS))


class RetainedCoverageFixture:
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(directory).resolve()
        init_repository(self.root)
        (self.root / ".gitignore").write_text("/.agent/tmp/\n", encoding="utf-8")
        self.coverage = self.root / ".agent/tmp/coverage"
        self.coverage.mkdir(parents=True)
        self.source = self.root / "crates/cpu/src/lib.rs"
        self.source.parent.mkdir(parents=True)
        self.source.touch()
        self.enterContext(patch.object(verify, "REPO_ROOT", self.root))
        self.enterContext(patch.object(coverage_report, "__file__",
                                      str(self.root / "tools/verify/coverage_report.py")))
        self.enterContext(patch.object(coverage_report, "workspace_packages",
                                      return_value=([], {self.source.parents[1]: "cpu"})))
        clock = self.enterContext(patch.object(verify, "datetime"))
        clock.now.return_value = datetime(2026, 11, 30, 16, 0, 0)

    def coverage_attempt(self, marker, *, failure=None):
        stages = []
        directories = set()

        def execute(command, overrides, **options):
            run = Path(command[command.index("--run-dir") + 1])
            self.assertEqual(run.parent, self.coverage)
            self.assertTrue(run.is_dir())
            self.assertEqual(options["log_dir"], run)
            directories.add(run)
            if command[1] == coverage_run.SCRIPT:
                stage = command[2]
                stages.append(stage)
                if stage == "test":
                    self.assertEqual(list(run.iterdir()), [])
                    (run / "current.profraw").write_bytes(marker)
                    code = 1 if failure == "test" else 0
                    return code, "fixture test result", 1.0
                self.assertEqual((run / "current.profraw").read_bytes(), marker)
                if failure == "interrupt":
                    raise KeyboardInterrupt
                write_json(run / coverage_run.SCOPE, scope(self.root, ("cpu",), workspace=True))
                write_json(run / coverage_run.RAW_REPORT, llvm_document([self.source]))
                return 0, "fixture export result", 1.0
            self.assertEqual(command[1], "tools/verify/coverage_report.py")
            stages.append("summary")
            if failure == "write":
                (run / "gaps.md").mkdir()
            code = coverage_report.main(command[2:])
            return code, "fixture summary result", 1.0

        _, args = parse_args(["test", "coverage", "workspace"])
        phases = [("Coverage", select_coverage_commands())]
        with patch.object(verify, "execute_command", side_effect=execute), \
             contextlib.redirect_stdout(io.StringIO()) as output:
            code = verify.execute_diagnostic(args, phases, None, time.perf_counter())
        run, = directories
        return code, output.getvalue(), run, stages

class RetainedCoverageTests(RetainedCoverageFixture, unittest.TestCase):
    def test_failed_or_interrupted_steps_keep_inputs_and_earlier_success(self):
        code, output, prior, _ = self.coverage_attempt(b"prior counters")
        self.assertEqual(code, 0, output)
        saved = {path.name: path.read_bytes() for path in prior.iterdir()}
        cases = [("test", 1, "failed", "All ordinary crate tests", ["test"]),
                 ("write", 1, "failed", "Ordinary crate coverage summary", ["test", "export", "summary"]),
                 ("interrupt", 130, "interrupted", "Export ordinary crate coverage", ["test", "export"])]
        attempts = {prior}
        for failure, expected_code, status, name, stages in cases:
            with self.subTest(failure=failure):
                code, output, run, actual_stages = self.coverage_attempt(b"new counters", failure=failure)
                self.assertEqual(code, expected_code, output)
                self.assertEqual(actual_stages, stages)
                self.assertIn(f"Coverage {status} at {name}", output)
                self.assertIn(str(run), output)
                self.assertNotIn("Coverage reports complete", output)
                self.assertEqual((run / "current.profraw").read_bytes(), b"new counters")
                self.assertEqual((run / coverage_run.RAW_REPORT).is_file(), failure == "write")
                self.assertEqual((run / "summary.json").is_file(), failure == "write")
                self.assertFalse((run / "gaps.md").is_file())
                if failure == "write":
                    self.assertIn("Cannot write coverage reports", output)
                self.assertEqual({path.name: path.read_bytes() for path in prior.iterdir()}, saved)
                self.assertNotIn(run, attempts)
                attempts.add(run)
        code, output, retry, _ = self.coverage_attempt(b"retry counters")
        self.assertEqual(code, 0, output)
        self.assertNotIn(retry, attempts)
        self.assertIn(f"Coverage reports complete: {retry}", output)
        self.assertEqual({path.name: path.read_bytes() for path in prior.iterdir()}, saved)


if __name__ == "__main__":
    unittest.main()

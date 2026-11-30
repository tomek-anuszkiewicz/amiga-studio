"""Coverage summaries identify the executed test scope and reject stale data."""
import contextlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coverage_report
import coverage_windows


class CoverageReportTests(unittest.TestCase):
    def test_summary_records_selected_packages_without_claiming_workspace_coverage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            report = root / ".agent/tmp/coverage/summary.json"
            report.parent.mkdir(parents=True)
            source = root / "crates/gui/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text("fixture", encoding="utf-8")
            unselected = root / "crates/unselected/src/lib.rs"
            unselected.parent.mkdir(parents=True)
            unselected.write_text("fixture", encoding="utf-8")
            summary = {name: {"count": 4, "covered": 3, "percent": 75}
                       for name in ("lines", "functions", "regions")}
            files = [{"filename": str(source), "summary": summary},
                     {"filename": str(unselected), "summary": summary},
                     {"filename": str(root / "crates/retired/src/lib.rs"), "summary": summary},
                     {"filename": str(source.parent / "deleted.rs"), "summary": summary}]
            for item in files:
                item["segments"] = [[10, 1, 0, True, True, False], [10, 8, 0, False, False, False]]
            functions = [{"name": "fixture", "filenames": [item["filename"]], "count": 0,
                          "regions": [[10, 1, 10, 8, 0, 0, 0, 0]]} for item in files]
            detailed = report.with_name("coverage.json")
            detailed.write_text(json.dumps({"data": [{"totals": summary, "files": files,
                                                       "functions": functions}]}), encoding="utf-8")
            with patch.object(coverage_report, "__file__", str(root / "tools/verification/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {
                     root / "crates/gui": "gui", root / "crates/cpu": "cpu",
                     root / "crates/unselected": "unselected"})), \
                 contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(coverage_report.main(["--package", "gui", "--package", "cpu"]), 0)
            scope = json.loads(report.read_text(encoding="utf-8"))["verification_scope"]
            self.assertEqual(scope["test_packages"], ["cpu", "gui"])
            self.assertFalse(scope["full_workspace"])
            self.assertEqual(len(json.loads(report.read_text(encoding="utf-8"))["data"][0]["files"]), 1)
            self.assertIn("Excluded 3", output.getvalue())
            self.assertIn("75.00% (3/4)", output.getvalue())
            self.assertNotIn("workspace", output.getvalue())
            scoped = json.loads(detailed.read_text(encoding="utf-8"))["data"][0]
            self.assertEqual(len(scoped["functions"]), 1)
            self.assertEqual(scoped["functions"][0]["filenames"], [str(source)])
            self.assertIn("segments", scoped["files"][0])
            gaps = report.with_name("gaps.md").read_text(encoding="utf-8")
            self.assertIn("crates/gui/src/lib.rs", gaps)
            self.assertIn("10:1-10:8", gaps)
            self.assertIn("Function entries: 10:1", gaps)
            self.assertNotIn("unselected", gaps)
            self.assertNotIn("retired", gaps)

    def test_prepare_removes_old_summary_and_missing_export_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            report = root / ".agent/tmp/coverage/summary.json"
            report.parent.mkdir(parents=True)
            artifacts = [report, report.with_name("coverage.json"), report.with_name("gaps.md")]
            for artifact in artifacts:
                artifact.write_text("old measurement", encoding="utf-8")
            with patch.object(coverage_report, "__file__", str(root / "tools/verification/coverage_report.py")), \
                 contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(coverage_report.main(["--prepare"]), 0)
                self.assertFalse(report.exists())
                self.assertFalse(any(artifact.exists() for artifact in artifacts))
                self.assertEqual(coverage_report.main(["--package", "gui"]), 1)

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
        root = Path.cwd()
        filename = str(root / "example.rs")
        summary = {name: {"count": 2, "covered": 1} for name in ("lines", "functions", "regions")}
        functions = [{"name": name, "filenames": [filename], "count": count,
                      "regions": [[line, 1, line, 8, count, 0, 0, 0]]}
                     for name, count, line in (("generic_u8", 0, 10), ("generic_u16", 4, 10), ("unused", 0, 20))]
        document = {"verification_scope": {"test_packages": ["example"], "full_workspace": False},
                    "data": [{"files": [{"filename": filename, "summary": summary, "segments": []}],
                              "functions": functions}]}
        report = coverage_report.render_gaps(document, root)
        self.assertIn("Function entries: 20:1", report)
        self.assertNotIn("Function entries: 10:1", report)
        self.assertIn("Zero-count function-instance regions: 10:1-10:8, 20:1-20:8", report)
        self.assertIn("selected packages only", report)

    def test_summary_only_export_is_rejected_instead_of_claiming_no_gaps(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            report = root / ".agent/tmp/coverage/coverage.json"
            report.parent.mkdir(parents=True)
            report.write_text(json.dumps({"data": [{"files": []}]}), encoding="utf-8")
            with patch.object(coverage_report, "__file__", str(root / "tools/verification/coverage_report.py")), \
                 patch.object(coverage_report, "workspace_packages", return_value=([], {})), \
                 contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(coverage_report.main([]), 1)
            self.assertFalse(report.with_name("gaps.md").exists())


class WindowsCoverageTests(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(directory).resolve() / "tests" / "checkout with spaces"
        self.inputs = self.root / ".agent/tmp/coverage/attempt"
        self.inputs.mkdir(parents=True)
        self.target = self.root / coverage_windows.TARGET
        self.target.mkdir()
        self.report = self.inputs.parent / "coverage.json"

    def test_export_uses_current_test_and_auxiliary_binaries_with_a_short_llvm_command(self):
        tests = [self.target / f"test-{number:03d}-{'integration-case-' * 4}.exe" for number in range(245)]
        auxiliary = self.target / "auxiliary tool.exe"
        stale = self.target / "stale.exe"
        for path in (*tests, auxiliary, stale):
            path.touch()
        profile = self.inputs / "current.profraw"
        profile.touch()
        self.target.joinpath("stale.profraw").touch()
        inventory = {"rust-binaries": {path.stem: {"binary-path": str(path)} for path in tests},
                     "rust-build-meta": {"target-directory": str(self.target), "build-directory": str(self.target),
                                         "non-test-binaries": {"project": [{"path": auxiliary.name}],
                                                               "dependency": [{"path": "external.dll"}]}}}
        (self.inputs / "binaries.json").write_text(json.dumps(inventory), encoding="utf-8")

        def llvm(command, *, cwd, stdout, **options):
            self.assertEqual(cwd, self.root)
            if command[0:2] == ["profdata", "merge"]:
                self.assertEqual(Path(command[command.index("-f") + 1]).read_text(encoding="utf-8").splitlines(),
                                 [str(profile)])
                self.assertIn("-sparse", command)
                return subprocess.CompletedProcess(command, 0, stderr="")

            self.assertEqual(command[:3], ["cov", "export", "-format=text"])
            response, = (Path(argument[1:]) for argument in command if argument.startswith("@"))
            self.assertLess(len(subprocess.list2cmdline(command)), 1000)
            entries = response.read_text(encoding="utf-8").splitlines()
            self.assertGreater(sum(len(line) for line in entries), 32767)
            self.assertCountEqual(entries, [f'-object "{path.as_posix()}"' for path in (*tests, auxiliary)])
            excluded = command[command.index("-ignore-filename-regex") + 1]
            self.assertIsNone(re.search(excluded, str(self.root / "crates/cpu/src/lib.rs")))
            self.assertIsNotNone(re.search(excluded, str(self.root / "crates/cpu/tests/test_cpu.rs")))
            self.assertIsNotNone(re.search(excluded, str(self.root / "crates/cpu/src/cpu_tests.rs")))
            stdout.write(b'{"data": []}')
            return subprocess.CompletedProcess(command, 0, stderr=diagnostic)

        for diagnostic in ("warning: 312 functions have mismatched data\n", ""):
            with self.subTest(diagnostic=diagnostic), \
                 patch.object(coverage_windows, "workspace_packages", return_value=([{"id": "project"}], {})), \
                 patch.object(coverage_windows, "llvm_tools", return_value=("profdata", "cov")), \
                 patch.object(coverage_windows.subprocess, "run", side_effect=llvm) as launch, \
                 contextlib.redirect_stderr(io.StringIO()) as errors:
                if diagnostic:
                    with self.assertRaisesRegex(ValueError, "did not complete without diagnostics"):
                        coverage_windows.export(self.root, self.inputs)
                    self.assertFalse(self.report.exists())
                    self.assertIn(diagnostic.strip(), errors.getvalue())
                    (self.inputs / "coverage.json").unlink()
                else:
                    self.assertEqual(coverage_windows.export(self.root, self.inputs), 0)
                    self.assertEqual(json.loads(self.report.read_text(encoding="utf-8")), {"data": []})
                self.assertEqual(launch.call_count, 2)

    def test_nextest_runs_the_same_binaries_inventory_that_was_collected(self):
        setup = {"CARGO_LLVM_COV": "1", "RUSTC_WRAPPER": r"D:\Coverage Tools\cargo-llvm-cov.exe"}
        settings = "".join(f'$env:{key}="' + "".join(f"`u{{{ord(char):x}}}" for char in value) + '"\n'
                           for key, value in setup.items())
        with patch.dict(coverage_windows.os.environ, {}, clear=True), \
             patch.object(coverage_windows.subprocess, "run", side_effect=[
                 subprocess.CompletedProcess([], 0, stdout=settings),
                 subprocess.CompletedProcess([], 0),
                 subprocess.CompletedProcess([], 42),
             ]) as launch:
            self.assertEqual(coverage_windows.run_tests(self.root, self.inputs, ["-p", "cpu"]), 42)
        show_env, collect, run = launch.call_args_list
        self.assertEqual(show_env.args[0], ["cargo", "llvm-cov", "show-env", "--pwsh"])
        self.assertEqual(show_env.kwargs["env"]["CARGO_BUILD_BUILD_DIR"], str(self.target))
        self.assertEqual(collect.args[0][:7], ["cargo", "nextest", "list", "--list-type", "binaries-only",
                                             "--message-format", "json"])
        self.assertEqual(collect.args[0][-2:], ["-p", "cpu"])
        inventory = collect.kwargs["stdout"].name
        self.assertEqual(run.args[0][:5], ["cargo", "nextest", "run", "--binaries-metadata", inventory])
        self.assertEqual(run.args[0][-7:], [".config/nextest.toml", "--profile", "default", "--retries", "0",
                                          "--no-tests", "fail"])
        self.assertIn("--no-fail-fast", run.args[0])
        self.assertEqual(collect.kwargs["env"], run.kwargs["env"])
        self.assertEqual(run.kwargs["env"]["RUSTC_WRAPPER"], setup["RUSTC_WRAPPER"])
        self.assertEqual(run.kwargs["env"]["LLVM_PROFILE_FILE"], str(self.inputs / "%p-%m.profraw"))


if __name__ == "__main__":
    unittest.main()

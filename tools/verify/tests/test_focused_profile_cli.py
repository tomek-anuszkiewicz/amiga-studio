"""Focused routes reuse completion profile commands and saved coverage inputs."""

import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.artifacts.tests.test_verification_case_report import init_repository
from verification_profile_fixtures import (
    BROWSER_COMMANDS, BROWSER_OBSERVATION_COMMAND, NATIVE_CASES, WEB_BUILD_COMMAND, native_command,
)
from coverage_fixtures import REPORTS, llvm_document, scope, write_json

import commands
import coverage_report
import coverage_run
import verify
from cli import parse_args


NATIVE_INPUT_COMMAND = [sys.executable, "tests/e2e/native_player_input/test_right_arrow.py"]
NATIVE_GAME_FLOPPY_COMMAND = [sys.executable, "tests/e2e/game_floppy/test_native_game_floppy.py"]


class FocusedProfileTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        init_repository(self.root)
        self.enterContext(patch.object(commands, "REPO_ROOT", self.root))
        self.enterContext(patch.object(verify, "REPO_ROOT", self.root))

    def selected_commands(self, words, **options):
        _, args = parse_args(words)
        return [command for _, group in commands.select_phases(args, **options) for _, command, _ in group]

    def test_quality_routes_select_existing_checks_without_writing_results_in_plan(self):
        results = self.root / "shared results"
        forms = (
            (["check", "frontmatter"], [sys.executable, "tools/verify/check/check_obsidian_frontmatter.py"]),
            (["check", "unused", "public", "workspace"],
             [sys.executable, "tools/verify/unused_public_workspace.py", "--results-dir", str(results)]),
        )
        for words, command in forms:
            with self.subTest(words=words), contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(self.selected_commands(words, results_dir=results), [command])
                self.assertEqual(verify.main([*words, "--plan", "--results-dir", str(results)]), 0)
                self.assertIn(subprocess.list2cmdline(command), output.getvalue())
        self.assertFalse(results.exists())
        self.assertFalse((self.root / ".agent").exists())

    def test_browser_default_and_each_case_start_with_both_profile_builds(self):
        cases = dict(zip(("disk-write-back", "worker-runtime", "browser-game-floppy-01"),
                         (command for _, command in BROWSER_COMMANDS), strict=True))
        for selector in ([], *([key] for key in cases)):
            with self.subTest(selector=selector):
                expected = [cases[selector[0]]] if selector and selector[0] in cases else list(cases.values())
                self.assertEqual(self.selected_commands(["test", "e2e", "run", "--group", "browser",
                                                         *(("case", selector[0]) if selector else ())]),
                                 [WEB_BUILD_COMMAND, BROWSER_OBSERVATION_COMMAND, *expected])

    def test_browser_build_failure_prevents_case_execution(self):
        builds = [WEB_BUILD_COMMAND, BROWSER_OBSERVATION_COMMAND]
        for index, failed_build in enumerate(builds):
            with (self.subTest(failed_build=failed_build),
                  patch.object(verify, "execute_command", side_effect=lambda command, *_a, **_kw: (
                      int(command == failed_build), "build result", 0.1,
                  )) as launch, contextlib.redirect_stdout(io.StringIO()) as output):
                self.assertEqual(verify.main(["test", "e2e", "run", "case", "disk-write-back"]), 1)
            self.assertEqual([call.args[0] for call in launch.call_args_list], builds[:index + 1])
            self.assertIn("[MISSING]", output.getvalue())

    def test_native_default_and_each_case_use_the_profile_release_commands(self):
        cases = {label.split()[0]: native_command(target, test) for label, target, test in NATIVE_CASES}
        cases["NATIVE-INPUT-01"] = NATIVE_INPUT_COMMAND
        for launch in ("library", "diagnostic"):
            cases[f"native-{launch}-quicksave"] = [
                sys.executable, "tests/e2e/native_quicksave/test_native_quicksave.py", "--launch", launch,
            ]
        cases["native-game-floppy-01"] = NATIVE_GAME_FLOPPY_COMMAND
        with patch.object(sys, "platform", "win32"):
            for selector in ([], *([key] for key in cases)):
                with self.subTest(selector=selector):
                    expected = [cases[selector[0]]] if selector and selector[0] in cases else list(cases.values())
                    self.assertEqual(self.selected_commands(["test", "e2e", "run", "--group", "native",
                                                             *(("case", selector[0]) if selector else ())]), expected)

    def test_bare_end_to_end_selection_includes_native_cases_only_on_windows(self):
        windows_commands = [native_command(target, test) for _, target, test in NATIVE_CASES]
        windows_commands.append(NATIVE_INPUT_COMMAND)
        windows_commands.extend([sys.executable, "tests/e2e/native_quicksave/test_native_quicksave.py",
                                 "--launch", launch] for launch in ("library", "diagnostic"))
        windows_commands.append(NATIVE_GAME_FLOPPY_COMMAND)
        for host in ("win32", "linux", "darwin"):
            with self.subTest(host=host), patch.object(sys, "platform", host):
                actual = self.selected_commands(["test", "e2e", "run"])
            native = windows_commands if host == "win32" else []
            self.assertEqual(actual, [*native, WEB_BUILD_COMMAND,
                                      BROWSER_OBSERVATION_COMMAND, *(command for _, command in BROWSER_COMMANDS)])

    def test_inventory_lists_exact_case_ids_by_group_without_dispatch(self):
        for group, platform, expected in (
            ("native", "Windows MSVC", ["APP-01", "APP-02", "EXT-06", "NATIVE-INPUT-01",
                                        "native-library-quicksave", "native-diagnostic-quicksave",
                                        "native-game-floppy-01"]),
            ("browser", "Chromium", ["disk-write-back", "worker-runtime", "browser-game-floppy-01"]),
        ):
            with self.subTest(group=group), contextlib.redirect_stdout(io.StringIO()) as output, \
                 patch.object(verify, "execute_command") as launch:
                self.assertEqual(verify.main(["test", "e2e", "inventory", "--group", group]), 0)
            launch.assert_not_called()
            self.assertEqual([line.partition(" - ")[0] for line in output.getvalue().splitlines()],
                             [f"{case} ({group}, {platform})" for case in expected])

    def test_explicit_native_selection_rejects_an_unsupported_host(self):
        cases = ("APP-01", "NATIVE-INPUT-01", "native-library-quicksave", "native-diagnostic-quicksave",
                 "native-game-floppy-01")
        for host in ("linux", "darwin"):
            for case in cases:
                with (self.subTest(host=host, case=case), patch.object(sys, "platform", host),
                      contextlib.redirect_stderr(io.StringIO()) as output,
                      patch.object(verify, "execute_command") as launch,
                      self.assertRaises(SystemExit) as error):
                    verify.main(["test", "e2e", "run", "case", case])
                launch.assert_not_called()
                self.assertEqual(error.exception.code, 2)
                self.assertIn("only on Windows with the MSVC Rust target", output.getvalue())

    def test_native_group_reports_the_unsupported_host_without_dispatch(self):
        for host in ("linux", "darwin"):
            with (self.subTest(host=host), patch.object(sys, "platform", host),
                  contextlib.redirect_stdout(io.StringIO()) as output,
                  patch.object(verify, "execute_command") as launch):
                self.assertEqual(verify.main(["test", "e2e", "run", "--group", "native"]), 0)
            launch.assert_not_called()
            self.assertIn("[SKIP] Native end-to-end cases run only on Windows with the MSVC Rust target.",
                          output.getvalue())

    def test_invalid_focused_selectors_fail_without_dispatch(self):
        forms = (
            ["check", "frontmatter", "case", "test"],
            ["check", "unused", "public", "workspace", "crate", "cpu"],
            ["test", "coverage", "export", "saved", "crate", "cpu"],
            ["test", "coverage", "report", "saved", "crate"],
            ["test", "coverage", "report", "saved", "crate", "cpu_tests"],
            ["test", "browser", "save-exchange"],
            ["test", "native", "APP-03"],
            ["test", "desktop", "APP-01"],
        )
        packages = {self.root / "crates/cpu_tests": "cpu_tests"}
        for words in forms:
            with (self.subTest(words=words), patch.object(commands, "workspace_packages", return_value=([], packages)),
                  patch.object(verify, "execute_command") as launch, contextlib.redirect_stderr(io.StringIO()),
                  self.assertRaises(SystemExit) as error):
                verify.main([*words, "--plan"])
            launch.assert_not_called()
            self.assertEqual(error.exception.code, 2)

    def test_coverage_export_only_dispatches_requested_run(self):
        saved = self.root / "saved coverage"
        selected = [sys.executable, "tools/verify/coverage_run.py", "export", "--run-dir", str(saved)]
        with (patch.object(verify, "execute_command", return_value=(0, "exported", 0.1)) as launch,
              patch.object(verify, "allocate_coverage_run") as allocate,
              contextlib.redirect_stdout(io.StringIO()) as output):
            self.assertEqual(verify.main(["test", "coverage", "export", saved.name, "--plan"]), 0)
            launch.assert_not_called()
            self.assertIn(subprocess.list2cmdline(selected), output.getvalue())
            self.assertNotIn("<coverage-run-dir>", output.getvalue())
            self.assertFalse(saved.exists())
            self.assertFalse((self.root / ".agent").exists())
            saved.mkdir()
            self.assertEqual(verify.main(["test", "coverage", "export", str(saved)]), 0)
        allocate.assert_not_called()
        launch.assert_called_once()
        self.assertEqual(launch.call_args.args[0], selected)

    def test_coverage_report_resumes_saved_scope_and_preserves_existing_artifacts(self):
        packages = {self.root / "crates" / package: package for package in ("cpu", "gui", "cpu_tests")}
        source = self.root / "crates/cpu/src/lib.rs"
        other_source = self.root / "crates/gui/src/lib.rs"
        for path in (source, other_source):
            path.parent.mkdir(parents=True)
            path.touch()

        def summarize(command, overrides, **options):
            self.assertEqual(command[:2], [sys.executable, "tools/verify/coverage_report.py"])
            return coverage_report.main(command[2:]), "report finished", 0.1

        runs = (
            ("one-package", scope(self.root, ("cpu",)), [], [source]),
            ("workspace", scope(self.root, ("cpu", "gui"), workspace=True), [], [source, other_source]),
            ("specified-package", scope(self.root, ("cpu",)), ["crate", "cpu"], [source]),
        )
        with (patch.object(commands, "workspace_packages", return_value=([], packages)),
              patch.object(coverage_report, "__file__", str(self.root / "tools/verify/coverage_report.py")),
              patch.object(coverage_report, "workspace_packages", return_value=([], packages)),
              patch.object(verify, "execute_command", side_effect=summarize),
              patch.object(verify, "allocate_coverage_run") as allocate):
            for name, metadata, selector, expected_sources in runs:
                with self.subTest(run=name), contextlib.redirect_stdout(io.StringIO()) as output:
                    saved = self.root / name
                    saved.mkdir()
                    write_json(saved / coverage_run.SCOPE, metadata)
                    exported = saved / coverage_run.RAW_REPORT
                    write_json(exported, llvm_document([source, other_source]))
                    initial_export = exported.read_bytes()
                    report = ["test", "coverage", "report", str(saved)]
                    self.assertEqual(verify.main([*report, "crate", "gui"]), 1)
                    self.assertIn("does not match the requested test packages", output.getvalue())
                    self.assertTrue(all(not (saved / artifact).exists() for artifact in REPORTS))
                    self.assertEqual(verify.main([*report, *selector]), 0, output.getvalue())
                    summary = json.loads((saved / "summary.json").read_bytes())
                    self.assertEqual(summary["verification_scope"], metadata)
                    self.assertEqual([item["filename"] for item in summary["data"][0]["files"]],
                                     [str(path) for path in expected_sources])
                    originals = [(saved / artifact).read_bytes() for artifact in REPORTS]
                    self.assertEqual(verify.main([*report, *selector]), 1)
                    self.assertEqual([(saved / artifact).read_bytes() for artifact in REPORTS], originals)
                    self.assertEqual(exported.read_bytes(), initial_export)
        allocate.assert_not_called()

"""Public selection of developer test launchers and fixture commands."""

import io
from contextlib import redirect_stdout
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from cli import parse_args
from commands import select_phases
import verify


def selected(*words):
    _, args = parse_args(list(words))
    command, = (item for _, commands in select_phases(args) for item in commands)
    return command[1:]


class LauncherSelectionTests(unittest.TestCase):
    def test_rust_passes_supported_cargo_commands_and_native_options(self):
        for cargo in (
            ["cargo", "test", "-p", "config", "--", "test_default_config", "--exact"],
            ["cargo", "nextest", "run", "-p", "config", "-E", "test(=test_default_config)"],
            ["cargo", "llvm-cov", "nextest", "-p", "config"],
        ):
            with self.subTest(cargo=cargo):
                command, env = selected("runner", "rust", "--", *cargo)
                self.assertEqual(command, [sys.executable, "tools/verify/run_rust_tests.py", "--", *cargo])
                self.assertEqual(env, {})

    def test_python_launchers_preserve_ids_and_options(self):
        test_id = "test_report.ArtifactReportTests.test_missing_creation_time_is_explicit"
        unittest_options = ["-q", f"tools.artifacts.tests.{test_id}"]
        parallel_options = ["--workers", "2", "-s", "tools/artifacts/tests", "-p", "test_report.py",
                            "--report", ".agent/tmp/test reports/result.json", test_id]
        for action, script, options in (
            ("unittest", "run_unittest.py", unittest_options),
            ("python", "run_tests.py", parallel_options),
        ):
            with self.subTest(action=action):
                command, env = selected("runner", action, "--", *options)
                self.assertEqual(command, [sys.executable, f"tools/verify/{script}", *options])
                self.assertEqual(env, {})

    def test_raw_arguments_require_a_separator_before_the_launcher_arguments(self):
        for arguments in (["rust", "cargo", "test", "--", "--exact"],
                          ["unittest", "tests.Class.test_case"], ["python", "--workers", "2"]):
            with self.subTest(arguments=arguments), self.assertRaisesRegex(ValueError, "followed by"):
                selected("runner", *arguments)

    def test_rust_rejects_commands_that_do_not_run_tests(self):
        for cargo in (["cargo", "build"], ["cargo", "test", "--no-run"], ["cargo", "nextest", "list"]):
            with self.subTest(cargo=cargo), self.assertRaisesRegex(ValueError, "cargo test"):
                selected("runner", "rust", "--", *cargo)

    def test_python_rejects_private_worker_options(self):
        for options in (["--worker", "request.json"], ["--worker=request.json"]):
            with self.subTest(options=options), self.assertRaisesRegex(ValueError, "worker mode"):
                selected("runner", "python", "--", *options)

    def test_unittest_rejects_empty_selection_and_private_architecture_mode(self):
        with self.assertRaisesRegex(ValueError, "TEST_ID"):
            selected("runner", "unittest", "--")
        with self.assertRaisesRegex(ValueError, "check architecture"):
            selected("runner", "unittest", "--", "--architecture")

    def test_kickstart_copy_selects_the_fixture_script_with_a_literal_path(self):
        destination = "-private fixture.rom"
        command, env = selected("runner", "kickstart", "copy", destination)
        self.assertEqual(command, [sys.executable, "tools/verify/kickstart_fixture.py", "--", destination])
        self.assertEqual(env, {})
        for arguments in (["copy"], ["copy", " "], ["copy", "one.rom", "two.rom"], ["check", "one.rom"]):
            with self.subTest(arguments=arguments), self.assertRaisesRegex(ValueError, "kickstart copy PATH"):
                selected("runner", "kickstart", *arguments)

    def test_kickstart_copy_plan_creates_neither_the_fixture_nor_the_results_directory(self):
        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(io.StringIO()) as output:
            directory = Path(temporary)
            destination = directory / "private fixture.rom"
            results = directory / "verify results"
            self.assertEqual(verify.main(["runner", "kickstart", "copy", str(destination), "--plan",
                                          "--results-dir", str(results)]), 0)
            self.assertIn("tools/verify/kickstart_fixture.py", output.getvalue())
            self.assertIn(str(destination), output.getvalue())
            self.assertEqual(list(directory.iterdir()), [])


class SingleStepProfileTests(unittest.TestCase):
    def test_profiles_preserve_exact_case_and_sample_selection(self):
        for profile in ("test", "verification", "release"):
            with self.subTest(profile=profile):
                command, env = selected("test", "runner", "singlestep", "case", "test_add_b", "profile", profile,
                                        "sample", "5", "--exact")
                self.assertEqual(command, [sys.executable, "tools/verify/run_singlestep.py", "--profile", profile,
                                           "--case", "test_add_b", "--exact"])
                self.assertEqual(env, {"SINGLESTEP_FULL": "0", "SINGLESTEP_LIMIT": "5"})

    def test_default_profile_and_explicit_full_use_all_vectors(self):
        for selectors, profile in (([], "verification"), (["profile", "release", "full"], "release")):
            with self.subTest(selectors=selectors):
                command, env = selected("test", "runner", "singlestep", *selectors)
                self.assertEqual(command, [sys.executable, "tools/verify/run_singlestep.py", "--profile", profile])
                self.assertEqual(env, {"SINGLESTEP_FULL": "1", "SINGLESTEP_LIMIT": "all"})

    def test_rejects_invalid_profiles_and_conflicting_vector_counts(self):
        for selectors in (["profile", "dev"], ["profile", "test", "profile", "release"],
                          ["profile", "release", "sample", "1", "full"], ["profile", "test", "sample", "0"]):
            with self.subTest(selectors=selectors), self.assertRaises(ValueError):
                selected("test", "runner", "singlestep", *selectors)

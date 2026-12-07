"""Verify the Cargo workspace selection and native test argument forwarding."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from verifier_fixtures import copy_verifier_cli

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.artifacts.tests.test_verification_case_report import init_repository
from cli import parse_args
from commands import select_phases


class TestToolArguments(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        init_repository(self.root)

    def write(self, name, body):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8")

    def verify(self, *arguments, env=None):
        command = [sys.executable, "-B", "tools/verify/verify.py", "--log-level", "full", *arguments]
        return subprocess.run(command, cwd=self.root, env=env, capture_output=True,
                              encoding="utf-8", timeout=60)

    def test_workspace_runs_units_integration_sample_and_doctests_with_cargo_status(self):
        copy_verifier_cli(self.root / "tools/verify")
        self.write("Cargo.toml", '[workspace]\nresolver = "2"\nmembers = ["ordinary", "cpu_tests"]\n')
        for package in ("ordinary", "cpu_tests"):
            self.write(f"{package}/Cargo.toml",
                       f'[package]\nname = "{package}"\nversion = "0.0.0"\nedition = "2021"\n')
            self.write(f"{package}/src/lib.rs", f'#[test] fn {package}_unit() {{}}\n')
        self.write("ordinary/src/lib.rs", """/// ```
        /// assert_eq!(ordinary::value(), 8);
        /// ```
        pub fn value() -> u32 { 8 }
        #[test] fn ordinary_unit() {
            assert!(std::env::var_os("AMIGA_WORKSPACE_FIXTURE_FAIL").is_none());
        }
        """)
        self.write("ordinary/tests/integration.rs", "#[test] fn ordinary_integration() {}\n")
        self.write("cpu_tests/tests/sample.rs", """#[test] fn sampled_vectors() {
            let count = std::env::var("SINGLESTEP_LIMIT").ok()
                .and_then(|value| value.parse::<usize>().ok()).unwrap_or(50);
            assert_eq!(count, 50);
        }
        """)
        env = {key: value for key, value in os.environ.items()
               if key not in {"SINGLESTEP_LIMIT", "SINGLESTEP_FULL", "CARGO_TARGET_DIR"}}
        env["CARGO_TARGET_DIR"] = str(self.root / "target")
        output = self.verify("test", "rust", "workspace", env=env)
        self.assertEqual(output.returncode, 0, output.stdout + output.stderr)
        for case in ("ordinary_unit", "ordinary_integration", "cpu_tests_unit", "sampled_vectors"):
            self.assertEqual(output.stdout.count(f"test {case} ... ok"), 1, output.stdout)
        self.assertEqual(output.stdout.count(" - value (line "), 1, output.stdout)
        env["AMIGA_WORKSPACE_FIXTURE_FAIL"] = "1"
        direct = subprocess.run(["cargo", "test", "--workspace"], cwd=self.root, env=env,
                                capture_output=True, encoding="utf-8", timeout=60)
        failure = self.verify("test", "rust", "workspace", env=env)
        self.assertNotEqual(direct.returncode, 0)
        self.assertEqual(failure.returncode, direct.returncode, failure.stdout + failure.stderr)

    def test_cargo_and_test_arguments_arrive_on_their_own_side_of_separator(self):
        prefix = ["test", "rust", "crate", "cpu", "suite", "test_add", "case", "test_add_b"]
        for options, cargo_flags in ((["--", "--nocapture"], []),
                                     (["--release", "--", "--nocapture"], ["--release"])):
            with self.subTest(options=options):
                _, args = parse_args([*prefix, "--", *options])
                [(_, [(_, command, overrides)])] = select_phases(args)
                self.assertEqual(command, ["cargo", "test", "-p", "cpu", "--test", "test_add",
                                           *cargo_flags, "--", "test_add_b", "--nocapture"])
                self.assertEqual(overrides, {})

    def test_unittest_verbose_and_failfast_apply_in_the_launcher(self):
        copy_verifier_cli(self.root / "tools/verify")
        self.write("check/test_options.py", """import unittest
class Options(unittest.TestCase):
    def test_first_failure(self):
        self.fail("first failure")
    def test_later_case(self):
        self.fail("case only reached if failfast is disabled")
""")
        outcome = self.verify("test", "python", "directory", "check", "--", "-v", "-f")
        self.assertEqual(outcome.returncode, 1)
        output = outcome.stdout + outcome.stderr
        self.assertIn("test_first_failure", output)
        self.assertIn("Ran 1 test", output)
        self.assertNotIn("test_later_case", output)


if __name__ == "__main__":
    unittest.main()

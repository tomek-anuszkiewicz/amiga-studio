"""Compare Verify selections, outputs and failure status on isolated Rust workspaces."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from verifier_fixtures import copy_verifier_cli

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.artifacts.tests.test_verification_case_report import TASK_CONTEXT, init_repository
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

    def verify(self, *arguments, env=None, log_level="full"):
        command = [sys.executable, "-B", "tools/verify/verify.py", "--log-level", log_level, *arguments]
        return subprocess.run(command, cwd=self.root, env=env, capture_output=True,
                              encoding="utf-8", timeout=120)

    def package(self, name):
        self.write(f"{name}/Cargo.toml",
                   f'[package]\nname = "{Path(name).name}"\nversion = "0.0.0"\nedition = "2021"\n')

    def rust_test(self, marker, item, body=""):
        return f'#[test] fn {item}() {{ {self.record(marker)} {body} }}\n'

    def record(self, marker):
        return ('std::fs::OpenOptions::new().write(true).create_new(true).open(std::path::Path::new('
                f'&std::env::var("AMIGA_MARKER_DIR").unwrap()).join("{marker}")).unwrap();')

    def environment(self):
        env = {key: value for key, value in os.environ.items()
               if not key.startswith(("SINGLESTEP_", "AMIGA_TEST_", "NEXTEST_"))}
        env.update(CARGO_TARGET_DIR=str(self.root / "target"), CARGO_BUILD_BUILD_DIR=str(self.root / "target"),
                   CARGO_BUILD_JOBS="2", AMIGA_MARKER_DIR=str(self.root / "markers"))
        return env

    def markers(self, env):
        path = Path(env["AMIGA_MARKER_DIR"])
        path.mkdir(exist_ok=True)
        return path

    def install_workspace(self):
        copy_verifier_cli(self.root / "tools/verify")
        self.write("Cargo.toml", '[workspace]\nresolver = "2"\n'
                   'members = ["gui", "crates/cpu_tests", "docs_only"]\ndefault-members = ["gui"]\n')
        for name in ("gui", "crates/cpu_tests", "docs_only"):
            self.package(name)
        self.write("gui/src/lib.rs", self.rust_test("ordinary-unit", "ordinary_unit",
                   'assert!(std::env::var_os("AMIGA_TEST_FAIL_UNIT").is_none(), "ordinary failure marker");')
                   + "#[ignore]" + self.rust_test("ignored", "ignored_unit"))
        self.write("gui/tests/integration.rs", self.rust_test("ordinary-integration", "integration"))
        self.write("crates/cpu_tests/tests/ordinary.rs", self.rust_test("cpu-tests-integration", "cpu_tests_integration"))
        self.write("crates/cpu_tests/tests/test_singlestep.rs", f"""#[test] fn aggregate() {{
            {self.record("aggregate")}
            for (group, vectors) in [("ADD", 111), ("SUB", 127)] {{
                for vector in 0..vectors {{
                    std::fs::OpenOptions::new().write(true).create_new(true).open(
                        std::path::Path::new(&std::env::var("AMIGA_MARKER_DIR").unwrap())
                            .join(format!("{{group}}-{{vector}}"))).unwrap();
                }}
            }}
        }}
        """)
        with (self.root / "docs_only/Cargo.toml").open("a", encoding="utf-8") as manifest:
            manifest.write("\n[lib]\ntest = false\n")
        self.write("docs_only/src/lib.rs", f"""/// ```
        /// {self.record("docs-only-doctest")}
        /// assert!(std::env::var_os("AMIGA_TEST_FAIL_DOC").is_none(), "doctest failure marker");
        /// ```
        pub fn value() -> u32 {{ 8 }}
        """)

    def test_workspace_runs_all_targets_and_doctests_with_cargo_status(self):
        self.install_workspace()
        env = {**self.environment(), "SINGLESTEP_FULL": "0", "SINGLESTEP_LIMIT": "1"}
        path = self.markers(env)
        cargo = ["cargo", "test", "--workspace"]
        expected = {"ordinary-unit", "ordinary-integration", "cpu-tests-integration", "aggregate", "docs-only-doctest"}
        expected.update(f"{group}-{vector}" for group, count in (("ADD", 111), ("SUB", 127))
                        for vector in range(count))
        for fail_var, diagnostic in ((None, None), ("AMIGA_TEST_FAIL_UNIT", "ordinary failure marker"),
                                     ("AMIGA_TEST_FAIL_DOC", "doctest failure marker")):
            with self.subTest(failure=fail_var):
                failure_env = {**env, fail_var: "1"} if fail_var else env
                direct = subprocess.run(cargo, cwd=self.root, env=failure_env, capture_output=True,
                                        encoding="utf-8", timeout=120)
                if not fail_var:
                    self.assertEqual(direct.returncode, 0, direct.stdout + direct.stderr)
                    self.assertEqual({marker.name for marker in path.iterdir()}, expected)
                for marker in path.iterdir():
                    marker.unlink()
                output = self.verify("test", "rust", "workspace", env=failure_env)
                self.assertEqual(output.returncode, direct.returncode, output.stdout + output.stderr)
                if diagnostic:
                    self.assertEqual(direct.returncode, 101, direct.stdout + direct.stderr)
                    self.assertIn(diagnostic, output.stdout)
                else:
                    self.assertEqual({marker.name for marker in path.iterdir()}, expected)
                    self.assertEqual(output.stdout.count("cpu_tests::test_singlestep aggregate"), 1)
                    self.assertEqual(output.stdout.count(" - value (line "), 1)
                    self.assertNotIn("ignored", {marker.name for marker in path.iterdir()})
                    self.assertEqual(direct.stdout.count("test aggregate ... ok"), 1)
                    self.assertEqual(direct.stdout.count(" - value (line "), 1)
                for marker in path.iterdir():
                    marker.unlink()
        docs = self.verify("test", "rust", "crate", "docs_only", env=env)
        self.assertEqual(docs.returncode, 0, docs.stdout + docs.stderr)
        self.assertEqual({marker.name for marker in path.iterdir()}, {"docs-only-doctest"})

    def native_reports(self):
        for path in self.root.glob(".agent/task-archives/*/*/test-runs/*.jsonl"):
            rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
            if rows[0].get("producer") == "Rust native test cases":
                yield path, rows

    def test_workspace_keeps_dependency_warnings_advisory_and_runs_doctests(self):
        self.install_workspace()
        self.package("spare")
        self.write("spare/src/lib.rs", "pub fn value() {}\n")
        with (self.root / "gui/Cargo.toml").open("a", encoding="utf-8") as manifest:
            manifest.write('\n[dependencies]\nspare = { path = "../spare" }\n')
        for use_verify in (False, True):
            with self.subTest(use_verify=use_verify):
                env = self.environment()
                env["AMIGA_MARKER_DIR"] = str(self.root / f"markers-{use_verify}")
                markers = self.markers(env)
                if use_verify:
                    result = self.verify("test", "rust", "workspace", env=env)
                else:
                    result = subprocess.run(["cargo", "test", "--workspace"], cwd=self.root, env=env,
                                            capture_output=True, encoding="utf-8", timeout=120)
                output = result.stdout + result.stderr
                self.assertEqual(result.returncode, 0, output)
                self.assertIn("warning: unused dependency `spare`", output)
                self.assertTrue((markers / "ordinary-unit").is_file())
                self.assertTrue((markers / "docs-only-doctest").is_file())

    def test_archived_workspace_keeps_native_status_and_case_identity(self):
        self.install_workspace()
        env = self.environment() | TASK_CONTEXT
        markers = self.markers(env)
        for failure, native_code, case_name, failure_text in (
            ("AMIGA_TEST_FAIL_UNIT", 100, "ordinary_unit", "ordinary failure marker"),
            ("AMIGA_TEST_FAIL_DOC", 101, "value", "doctest failure marker"),
        ):
            with self.subTest(failure=failure):
                before = {path for path, _ in self.native_reports()}
                result = self.verify("test", "rust", "workspace", env={**env, failure: "1"})
                self.assertEqual(result.returncode, 101, result.stdout + result.stderr)
                self.assertIn(failure_text, result.stdout)
                failed_reports = [(path, rows) for path, rows in self.native_reports()
                                  if path not in before and rows[-1]["exit_code"]]
                (report, rows), = failed_reports
                self.assertEqual(rows[-1]["exit_code"], native_code)
                case, = [row for row in rows if row["event"] == "case_finished" and row["outcome"] == "failed"]
                self.assertIn(case_name, case["id"])
                native_log = (report.parent / case["artifact"]).read_text(encoding="utf-8")
                self.assertIn(failure_text, native_log)
                if native_code == 100:
                    self.assertEqual(case["suite"], "gui::gui")
                    self.assertGreater(case["seconds"], 0)
                    self.assertIn(failure_text, case["detail"])
                else:
                    self.assertEqual(case["suite"], "docs_only")
                    self.assertIsNone(case["seconds"])
                    diagnostic, = [row for row in rows if row["event"] == "case_diagnostic"]
                    self.assertEqual(diagnostic["id"], case["id"])
                    self.assertIn(failure_text, diagnostic["detail"])
                for marker in markers.iterdir():
                    marker.unlink()

    def test_standard_runs_each_independent_target_and_build_only_starts_none(self):
        self.install_workspace()
        env = self.environment()
        markers = self.markers(env)
        package = "crates/cpu_tests"
        (self.root / package / "tests/ordinary.rs").unlink()
        self.write(f"{package}/tests/test_ordinary.rs", self.rust_test("ordinary", "ordinary"))
        self.write(f"{package}/tests/test_failable.rs", self.rust_test("failable", "failable",
                   'assert!(std::env::var_os("STANDARD_FAIL").is_none(), "standard failure marker");'))
        with (self.root / package / "Cargo.toml").open("a", encoding="utf-8") as manifest:
            manifest.write('\n[[bench]]\nname = "custom_benchmark"\nharness = false\n')
        self.write(f"{package}/benches/custom_benchmark.rs", 'fn main() { ' + self.record("benchmark") + ' }')
        build = self.verify("runner", "build", env=env)
        self.assertEqual(build.returncode, 0, build.stdout + build.stderr)
        self.assertEqual(list(markers.iterdir()), [])
        release = self.root / "target/release"
        for name in ("test_ordinary", "test_failable", "test_singlestep", "custom_benchmark"):
            self.assertTrue(any(path.is_file() and path.suffix in {"", ".exe"}
                                for path in release.rglob(f"{name}-*")), build.stdout)
        for failure in (False, True):
            with self.subTest(failure=failure):
                selected = self.verify("test", "runner", "standard",
                                       env={**env, "STANDARD_FAIL": "1"} if failure else env)
                self.assertEqual(selected.returncode, int(failure), selected.stdout + selected.stderr)
                if failure:
                    self.assertIn("standard failure marker", selected.stdout)
                self.assertEqual({marker.name for marker in markers.iterdir()}, {"ordinary", "failable"})
                for marker in markers.iterdir():
                    marker.unlink()

    def test_focused_target_and_case_preserve_profile_filter_and_visible_success(self):
        self.install_workspace()
        env = self.environment()
        markers = self.markers(env)
        self.write("gui/src/lib.rs", f'''/// ```
        /// {self.record("unexpected-doctest")}
        /// ```
        pub fn check_profile() {{}}
        ''')
        self.write("gui/tests/other.rs", self.rust_test("wrong-binary", "check_profile"))
        self.write("gui/tests/integration.rs",
                   self.rust_test("exact", "check_profile",
                                    'println!("visible fixture marker"); '
                                    'assert_eq!(cfg!(debug_assertions), std::env::var_os("FIXTURE_RELEASE").is_none()); '
                                    'assert!(std::env::var_os("FIXTURE_FAIL_EXACT").is_none(), "exact failure marker");')
                   + self.rust_test("substring", "check_profile_extra")
                   + "#[ignore]" + self.rust_test("ignored", "check_profile_ignored"))
        prefix = ("test", "rust", "crate", "gui", "suite", "integration", "case")
        for build_args, expected, exact in (((), {"exact", "substring"}, ()),
                                           (("--release",), {"exact"}, ("--exact",)),
                                           (("--profile=release",), {"exact"}, ("--exact",))):
            with self.subTest(build_args=build_args):
                run_env = {**env, "FIXTURE_RELEASE": "1"} if build_args else env
                result = self.verify(*prefix, "check_profile", *exact, "--", *build_args, "--", "--nocapture",
                                     env=run_env, log_level="warn")
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertIn("visible fixture marker", result.stdout)
                self.assertEqual({marker.name for marker in markers.iterdir()}, expected)
                for marker in markers.iterdir():
                    marker.unlink()
        for skip in (("--skip", "check_profile_extra"), ("--skip=check_profile_extra",)):
            with self.subTest(skip=skip):
                result = self.verify(*prefix, "check_profile", "--", "--", *skip, env=env)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertEqual({marker.name for marker in markers.iterdir()}, {"exact"})
                (markers / "exact").unlink()
        for skip in (("--skip=--exact",), ("--skip", "--exact"), ("--skip=--ignored",), ("--skip", "--ignored")):
            with self.subTest(skip=skip):
                direct = subprocess.run(["cargo", "test", "-p", "gui", "--test", "integration", "--",
                                         "check_profile", *skip], cwd=self.root, env=env, capture_output=True,
                                        encoding="utf-8", timeout=120)
                self.assertEqual(direct.returncode, 0, direct.stdout + direct.stderr)
                self.assertEqual({marker.name for marker in markers.iterdir()}, {"exact", "substring"})
                for marker in markers.iterdir():
                    marker.unlink()
                result = self.verify(*prefix, "check_profile", "--", "--", *skip, env=env)
                self.assertEqual(result.returncode, direct.returncode, result.stdout + result.stderr)
                self.assertEqual({marker.name for marker in markers.iterdir()}, {"exact", "substring"})
                for marker in markers.iterdir():
                    marker.unlink()
        for case in ("profile", "check_profile_ignored"):
            result = self.verify(*prefix, case, "--exact", env=env)
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("--exact selected 0 tests", result.stdout)
        ignored = self.verify(*prefix, "check_profile_ignored", "--exact", "--", "--", "--ignored", env=env)
        self.assertEqual(ignored.returncode, 0, ignored.stdout + ignored.stderr)
        self.assertEqual({marker.name for marker in markers.iterdir()}, {"ignored"})
        for marker in markers.iterdir():
            marker.unlink()
        for fail in (False, True):
            with self.subTest(fail=fail):
                run_env = {**env, "FIXTURE_FAIL_EXACT": "1"} if fail else env
                before = {path for path, _ in self.native_reports()}
                visible = self.verify(*prefix, "check_profile", "--exact", "--", "--", "--nocapture",
                                      env=run_env | TASK_CONTEXT, log_level="warn")
                self.assertEqual(visible.returncode, int(fail), visible.stdout + visible.stderr)
                self.assertIn("visible fixture marker", visible.stdout)
                if fail:
                    self.assertIn("exact failure marker", visible.stdout)
                self.assertEqual({marker.name for marker in markers.iterdir()}, {"exact"})
                (report, rows), = [(path, rows) for path, rows in self.native_reports() if path not in before]
                finishes = [row for row in rows if row["event"] == "case_finished"]
                case, = [row for row in finishes if row["outcome"] != "skipped"]
                self.assertEqual((case["suite"], case["id"], case["outcome"]),
                                 ("gui::integration", "check_profile", "failed" if fail else "passed"))
                self.assertGreater(case["seconds"], 0)
                skipped, = [row for row in finishes if row["outcome"] == "skipped"]
                self.assertEqual((skipped["suite"], skipped["id"]), ("gui::integration", "check_profile_ignored"))
                self.assertEqual(rows[-1]["exit_code"], 100 if fail else 0)
                if fail:
                    attempt_log = (report.parent / case["artifact"]).read_text(encoding="utf-8")
                    self.assertIn("exact failure marker", attempt_log)
                for marker in markers.iterdir():
                    marker.unlink()
        failure = self.verify(*prefix, "check_profile", "--exact", "--", "--", "--nocapture",
                              env={**env, "FIXTURE_FAIL_EXACT": "1"}, log_level="warn")
        self.assertEqual(failure.returncode, 1, failure.stdout + failure.stderr)
        self.assertIn("exact failure marker", failure.stdout)
        self.assertEqual({marker.name for marker in markers.iterdir()}, {"exact"})

    def test_focused_exact_passthrough_counts_ordinary_tests_and_doctests_together(self):
        self.install_workspace()
        self.write("gui/tests/duplicate.rs", self.rust_test("duplicate", "integration"))
        env = self.environment() | TASK_CONTEXT
        markers = self.markers(env)
        for crate, case, flags, expected, diagnostic in (
            ("gui", "ordinary_unit", (), {"ordinary-unit"}, None),
            ("docs_only", None, (), {"docs-only-doctest"}, None),
            ("gui", "missing", (), set(), "--exact ran 0 tests"),
            ("gui", "ignored_unit", (), set(), "--exact ran 0 tests"),
            ("gui", "ignored_unit", ("--ignored",), {"ignored"}, None),
            ("gui", "integration", (), {"ordinary-integration", "duplicate"}, "--exact ran 2 tests"),
        ):
            with self.subTest(crate=crate, case=case, flags=flags):
                selector = ("case", case) if case is not None else ()
                result = self.verify("test", "rust", "crate", crate, *selector, "--", "--", "--exact", *flags, env=env)
                self.assertEqual(result.returncode, int(diagnostic is not None), result.stdout + result.stderr)
                self.assertEqual({marker.name for marker in markers.iterdir()}, expected)
                self.assertIn(f"Doc-tests {crate}", result.stdout)
                if diagnostic:
                    self.assertIn(diagnostic, result.stdout)
                for marker in markers.iterdir():
                    marker.unlink()
        before = {path for path, _ in self.native_reports()}
        outcome = self.verify("test", "rust", "crate", "gui", "case", "ordinary_unit", "--", "--", "--exact",
                              env={**env, "AMIGA_TEST_FAIL_UNIT": "1"})
        self.assertEqual(outcome.returncode, 1, outcome.stdout + outcome.stderr)
        self.assertIn("ordinary failure marker", outcome.stdout)
        rows, = [rows for path, rows in self.native_reports() if path not in before]
        self.assertEqual(rows[-1]["exit_code"], 101)

    def test_cargo_and_test_arguments_arrive_on_their_own_side_of_separator(self):
        prefix = ["test", "rust", "crate", "cpu", "suite", "test_add", "case", "test_add_b"]
        for options, cargo_flags in ((["--", "--nocapture"], []),
                                     (["--release", "--", "--nocapture"], ["--release"]),
                                     (["--profile", "release", "--", "--nocapture"], ["--cargo-profile", "release"])):
            with self.subTest(options=options):
                _, args = parse_args([*prefix, "--", *options])
                [(_, [(_, command, overrides)])] = select_phases(args)
                self.assertEqual(command[:3], ["cargo", "nextest", "run"])
                self.assertEqual(command[command.index("-p"):],
                                 ["-p", "cpu", "--test", "test_add", *cargo_flags, "--", "test_add_b", "--nocapture"])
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

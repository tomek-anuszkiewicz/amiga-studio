"""Launcher ownership and Rust completion contracts on tiny process fixtures."""
import argparse
import contextlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import run_singlestep


class LauncherTests(unittest.TestCase):
    def options(self):
        return argparse.Namespace(full=True, case=None, exact=False, profile="verification",
                                  test_args=[])

    def run_fixture(self, directory, test_code, report_code, status, completed=2):
        events = []
        def call(command, **kwargs):
            events.append(command[0])
            metadata = json.loads((directory / "run.json").read_text())
            metadata.update(status=status, selected_tests=2, completed_tests=completed)
            (directory / "run.json").write_text(json.dumps(metadata))
            if report_code is not None:
                timing = dict(run_id=metadata["id"], execution_seconds=0.1, finalization_seconds=0.2,
                              pipeline_seconds=0.3, report_exit_code=report_code)
                (directory / "timing.json").write_text(json.dumps(timing))
            self.assertEqual(kwargs["env"]["SINGLESTEP_CASE"], "")
            self.assertEqual(kwargs["env"]["SINGLESTEP_EXACT"], "0")
            self.assertEqual(command, ["silicon", "--quiet", "--nocapture"])
            return test_code
        with patch.object(run_singlestep.subprocess, "call", side_effect=call), \
             contextlib.redirect_stdout(io.StringIO()):
            code = run_singlestep.execute_tests("silicon", self.options(), directory)
        self.assertEqual(events, ["silicon"])
        return code, json.loads((directory / "run.json").read_text())

    def test_failure_preserves_test_exit_code_without_launching_a_reporter(self):
        with tempfile.TemporaryDirectory() as temporary:
            code, metadata = self.run_fixture(Path(temporary), 101, 1, "failed")
            self.assertEqual(code, 101)
            self.assertEqual(metadata["status"], "failed")
            self.assertEqual(metadata["completed_tests"], 2)

    def test_report_failure_cannot_turn_successful_tests_into_success(self):
        with tempfile.TemporaryDirectory() as temporary:
            code, metadata = self.run_fixture(Path(temporary), 0, 1, "passed")
            self.assertEqual(code, 1)
            self.assertEqual(metadata["status"], "failed")

    def test_missing_report_or_unfinished_groups_are_incomplete(self):
        for status, completed, report_code in (("running", 0, None), ("passed", 1, 0),
                                               ("passed", 2, None)):
            with self.subTest(status=status, completed=completed, report_code=report_code), \
                 tempfile.TemporaryDirectory() as temporary:
                code, metadata = self.run_fixture(Path(temporary), 0, report_code, status, completed)
                self.assertEqual(code, 1)
                self.assertEqual(metadata["status"], "incomplete")

    def test_build_failure_never_runs_tests_or_aggregates_stale_results(self):
        with tempfile.TemporaryDirectory() as temporary, \
             patch.dict(run_singlestep.os.environ, {"SINGLESTEP_RESULTS_DIR": temporary}), \
             patch.object(run_singlestep, "build_artifact", return_value=(9, None)), \
             patch.object(run_singlestep, "execute_tests") as execute:
            directory = Path(temporary)
            previous = {"id": "previous", "status": "passed", "selected_tests": 2, "completed_tests": 2}
            (directory / "run.json").write_text(json.dumps(previous), encoding="utf-8")
            self.assertEqual(run_singlestep.main([]), 9)
            execute.assert_not_called()
            status = json.loads((directory / "run.json").read_text(encoding="utf-8"))
            self.assertNotEqual(status["id"], "previous")
            self.assertEqual((status["status"], status["exit_code"]), ("build_failed", 9))
            self.assertFalse((directory / "run.lock").exists())

    def test_forwarded_build_and_test_options_preserve_internal_selection_and_require_a_report(self):
        for profile_args in (["--release"], ["--profile", "release"], ["--profile=release"]):
            with self.subTest(profile_args=profile_args), tempfile.TemporaryDirectory() as temporary, \
                 patch.dict(run_singlestep.os.environ, {"SINGLESTEP_RESULTS_DIR": temporary}), \
                 patch.object(run_singlestep.subprocess, "Popen") as build, \
                 patch.object(run_singlestep.subprocess, "call", return_value=0) as execute, \
                 contextlib.redirect_stdout(io.StringIO()):
                executable = Path(temporary) / "silicon"
                executable.touch()
                self.build_response(build, executable)
                code = run_singlestep.main(["--profile", "test", "--case", "test_add_b", "--exact",
                                            "--", *profile_args, "--locked", "--", "--nocapture",
                                            "--test-threads", "1"])
                self.assertEqual(code, 1)
                self.assertEqual(build.call_args.args[0],
                                 ["cargo", "nextest", "list", "--list-type", "binaries-only", "--config-file",
                                  ".config/nextest.toml", "--message-format", "json", "--cargo-message-format",
                                  "json-render-diagnostics", "--cargo-profile", "release", "-p", "cpu_tests",
                                  "--test", "test_singlestep", "--locked"])
                self.assertEqual(execute.call_args.args[0], [str(executable), "--nocapture", "--test-threads", "1"])
                self.assertEqual(execute.call_args.kwargs["env"]["SINGLESTEP_CASE"], "test_add_b")
                self.assertEqual(execute.call_args.kwargs["env"]["SINGLESTEP_EXACT"], "1")
                metadata = json.loads((Path(temporary) / "run.json").read_text())
                self.assertEqual(metadata["profile"], "release")
                self.assertEqual(metadata["status"], "incomplete")

    def test_concurrent_owner_is_rejected_without_releasing_its_lock(self):
        with tempfile.TemporaryDirectory() as temporary, \
             patch.dict(run_singlestep.os.environ, {"SINGLESTEP_RESULTS_DIR": temporary}), \
             patch.object(run_singlestep, "build_artifact") as build, \
             contextlib.redirect_stderr(io.StringIO()):
            lock = Path(temporary) / "run.lock"
            lock.write_text("other process")
            self.assertEqual(run_singlestep.main([]), 1)
            build.assert_not_called()
            self.assertEqual(lock.read_text(), "other process")

    def build_response(self, launch, executable, exclude=None, invalid=None):
        rows = []
        for name, kind in (("test_singlestep", "test"), ("cpu", "lib")):
            if name == exclude:
                continue
            settings = dict(opt_level="3", debug_assertions=True, overflow_checks=True)
            if invalid and name == invalid[0]:
                settings[invalid[1]] = False if invalid[1] != "opt_level" else "0"
            rows.append(dict(reason="compiler-artifact", target=dict(name=name, kind=[kind]),
                             executable=str(executable) if kind == "test" else None, profile=settings))
        rows += [dict(reason="build-finished", success=True),
                 {"rust-binaries": {"cpu_tests::test_singlestep": {"binary-path": str(executable)}}}]
        process = launch.return_value.__enter__.return_value
        process.stdout = [json.dumps(row) + "\n" for row in rows]
        process.wait.return_value = 0

    def test_disabled_runtime_checks_cannot_be_selected_as_verification(self):
        for target in ("test_singlestep", "cpu"):
            for setting in ("opt_level", "debug_assertions", "overflow_checks"):
                with self.subTest(target=target, setting=setting), \
                     patch.object(run_singlestep.subprocess, "Popen") as launch:
                    self.build_response(launch, "silicon", invalid=(target, setting))
                    with self.assertRaisesRegex(RuntimeError, "debug assertions and overflow checks"):
                        run_singlestep.build_artifact("verification")

    def test_build_rejects_missing_artifact_records_and_nonexistent_executable(self):
        with tempfile.TemporaryDirectory() as temporary:
            for exclude, error in (("cpu", "including the CPU library"),
                                   ("test_singlestep", "existing test_singlestep executable"),
                                   (None, "existing test_singlestep executable")):
                with self.subTest(exclude=exclude), patch.object(run_singlestep.subprocess, "Popen") as launch:
                    executable = Path(temporary) / "silicon"
                    self.build_response(launch, executable, exclude=exclude)
                    with self.assertRaisesRegex(RuntimeError, error):
                        run_singlestep.build_artifact("verification")

    def test_build_keeps_adjacent_stderr_diagnostics_out_of_stdout_json(self):
        native_popen = run_singlestep.subprocess.Popen
        with tempfile.TemporaryDirectory() as temporary, \
             patch.object(run_singlestep.subprocess, "Popen") as launch, \
             contextlib.redirect_stderr(io.StringIO()) as diagnostics:
            executable = Path(temporary) / "silicon"
            executable.touch()
            self.build_response(launch, executable)
            test_process = launch.return_value.__enter__.return_value
            code = f"""import sys
rows = {test_process.stdout!r}
sys.stdout.write(''.join(rows[:2]))
sys.stdout.flush()
sys.stderr.write('Finished')
sys.stderr.flush()
sys.stdout.write(''.join(rows[2:]))
sys.stderr.write(' synthetic build progress\\n')
"""
            launch.side_effect = lambda _command, **options: native_popen(
                [sys.executable, "-u", "-c", code], **options)
            log = io.StringIO()
            self.assertEqual(run_singlestep.build_artifact("verification", log), (0, str(executable)))
            self.assertIn("Finished synthetic build progress", diagnostics.getvalue())
            self.assertEqual(log.getvalue(), diagnostics.getvalue())

    def test_nextest_build_accepts_cold_and_warm_artifacts_without_reusing_a_failed_build(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            files = {
                "Cargo.toml": '[workspace]\nresolver = "2"\nmembers = ["cpu", "cpu_tests"]\n'
                              '[profile.verification]\ninherits = "release"\ndebug-assertions = true\n'
                              'overflow-checks = true\n',
                ".config/nextest.toml": '[profile.default]\nretries = 0\n',
                "cpu/Cargo.toml": '[package]\nname = "cpu"\nversion = "0.0.0"\nedition = "2021"\n',
                "cpu/src/lib.rs": '#[deprecated(note = "fixture build warning")]\n'
                                  'pub fn value() -> u8 { 1 }\n',
                "cpu_tests/Cargo.toml": '[package]\nname = "cpu_tests"\nversion = "0.0.0"\n'
                                       'edition = "2021"\n[dev-dependencies]\ncpu = { path = "../cpu" }\n',
                "cpu_tests/tests/test_singlestep.rs": '#[test] fn aggregate() { assert_eq!(cpu::value(), 1); }\n',
            }
            for name, source in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source, encoding="utf-8")
            results = root / "results"
            results.mkdir()
            env = {"CARGO_TARGET_DIR": str(root / "target"), "CARGO_BUILD_BUILD_DIR": str(root / "target"),
                   "CARGO_BUILD_JOBS": "2", "SINGLESTEP_RESULTS_DIR": str(results),
                   "AMIGA_TEST_TASK_ID": "standalone"}
            (results / "run.json").write_text('{"id": "previous", "status": "passed"}', encoding="utf-8")
            with (patch.object(run_singlestep, "REPO_ROOT", root),
                  patch.dict(run_singlestep.os.environ, env),
                  patch.object(run_singlestep, "execute_tests") as execute):
                with contextlib.redirect_stderr(io.StringIO()) as cold:
                    code, executable = run_singlestep.build_artifact("verification")
                self.assertEqual(code, 0)
                self.assertTrue(Path(executable).is_file())
                self.assertIn("fixture build warning", cold.getvalue())
                with contextlib.redirect_stderr(io.StringIO()) as warm:
                    self.assertEqual(run_singlestep.build_artifact("verification"), (0, executable))
                self.assertIn("fixture build warning", warm.getvalue())
                with contextlib.redirect_stderr(io.StringIO()) as native:
                    fallback_code, fallback = run_singlestep.build_artifact(
                        "verification", cargo_args=("--no-fail-fast",))
                self.assertEqual((fallback_code, Path(fallback)), (0, Path(executable)))
                self.assertIn("fixture build warning", native.getvalue())
                (root / "cpu/src/lib.rs").write_text('compile_error!("fixture build failed");\n', encoding="utf-8")
                with contextlib.redirect_stderr(io.StringIO()) as diagnostics:
                    status = run_singlestep.main([])
                self.assertNotEqual(status, 0)
                self.assertTrue(Path(executable).is_file(), "fixture no longer has a stale binary")
                self.assertIn("fixture build failed", diagnostics.getvalue())
                execute.assert_not_called()
            metadata = json.loads((results / "run.json").read_text(encoding="utf-8"))
            self.assertNotEqual(metadata["id"], "previous")
            self.assertEqual((metadata["status"], metadata["exit_code"]), ("build_failed", status))

    def test_removed_sample_option_is_rejected_before_build(self):
        with patch.object(run_singlestep, "build_artifact") as build, contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as failure:
                run_singlestep.main(["--sample", "3"])
        self.assertEqual(failure.exception.code, 2)
        build.assert_not_called()


if __name__ == "__main__":
    unittest.main()

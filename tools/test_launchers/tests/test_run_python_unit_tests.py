"""Check case reports from the unittest launcher."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from textwrap import dedent
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.artifacts.tests.test_verification_case_report import TASK_CONTEXT, init_repository
from tools.artifacts.verification_case_report import CONTEXT


TOOLS = Path(__file__).resolve().parents[1]


class PythonUnitTestReportsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        init_repository(self.root)
        self.env = {key: value for key, value in os.environ.items() if key not in CONTEXT.values()}
        self.env.update(TASK_CONTEXT)

    def test_unittest_direct_and_discovery_keep_original_case_ids_and_outcomes(self):
        source = self.root / "test_fixture.py"
        source.write_text(dedent(r"""
            import time
            import unittest
            from pathlib import Path

            class Example(unittest.TestCase):
                def test_pass(self):
                    started = time.perf_counter()
                    time.sleep(0.02)
                    with Path("ledger").open("a") as log:
                        print("pass", time.perf_counter() - started, file=log)

                def test_failure(self):
                    with Path("ledger").open("a") as log:
                        print("failure", file=log)
                    print("native test marker")
                    self.assertEqual(17, 23)

                def test_decoy(self):
                    raise AssertionError("unexpected decoy selection")
            """), encoding="utf-8")

        selected = [("test_pass", ["test_fixture.Example.test_pass"], 0),
                    ("test_failure", ["discover", "-s", ".", "-p", "test_fixture.py", "-k", "test_failure"], 1)]
        for method, args, exit_code in selected:
            command = [sys.executable, "-B", str(TOOLS / "run_python_unit_tests.py"), *args]
            process = subprocess.run(command, cwd=self.root, env=self.env, stdout=subprocess.PIPE,
                                     stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", timeout=15)
            self.assertEqual(process.returncode, exit_code, process.stdout)
            path = next(Path(line.removeprefix("[REPORT] ")) for line in process.stdout.splitlines()
                        if line.startswith("[REPORT] "))
            rows = [json.loads(line) for line in path.with_suffix(".jsonl").read_text(
                encoding="utf-8").splitlines()]
            case, = [row for row in rows if row["event"] == "case_finished"]
            self.assertEqual(case["id"], f"test_fixture.Example.{method}")
            self.assertEqual(rows[-2]["completed"], 1)
            if exit_code:
                self.assertIn("17 != 23", case["detail"])
                self.assertIn("test_fixture.py", case["detail"])
                self.assertIn("native test marker", (path.parent / case["artifact"]).read_text())
            else:
                seconds = float((self.root / "ledger").read_text().splitlines()[0].split()[1])
                self.assertGreaterEqual(case["seconds"], seconds)
                self.assertLess(case["seconds"], rows[-1]["seconds"])
        self.assertEqual([line.split()[0] for line in (self.root / "ledger").read_text().splitlines()],
                         ["pass", "failure"])

    def test_empty_selection_returns_the_same_exit_as_standard_unittest(self):
        selected = ["discover", "-s", ".", "-p", "test_no_cases.py"]
        commands = [[sys.executable, "-m", "unittest", *selected],
                    [sys.executable, str(TOOLS / "run_python_unit_tests.py"), *selected]]
        native, reporting = [subprocess.run(command, cwd=self.root, env=self.env, encoding="utf-8",
                                            errors="replace", capture_output=True, timeout=10)
                             for command in commands]
        self.assertEqual(reporting.returncode, native.returncode, reporting.stderr)
        [location] = [line.removeprefix("[REPORT] ") for line in reporting.stdout.splitlines()
                      if line.startswith("[REPORT] ")]
        journal = Path(location).with_suffix(".jsonl")
        counts = [json.loads(line) for line in journal.read_text(encoding="utf-8").splitlines()][-2]
        self.assertEqual((counts["started"], counts["completed"]), (0, 0))

    def test_unittest_interrupt_preserves_completed_active_and_pending_cases(self):
        (self.root / "test_interrupt.py").write_text(dedent("""
            import unittest
            class Cases(unittest.TestCase):
                def test_first(self):
                    pass
                def test_interrupted(self):
                    print("entered interrupted case")
                    raise KeyboardInterrupt
                def test_pending(self):
                    self.fail("entered pending case")
            """), encoding="utf-8")
        command = [sys.executable, str(TOOLS / "run_python_unit_tests.py"), "test_interrupt"]
        process = subprocess.run(command, cwd=self.root, env=self.env, capture_output=True,
                                 encoding="utf-8", errors="replace", timeout=10)
        self.assertEqual(process.returncode, 130, process.stderr)
        [location] = [line.removeprefix("[REPORT] ") for line in process.stdout.splitlines()
                      if line.startswith("[REPORT] ")]
        path = Path(location)
        rows = [json.loads(line) for line in path.with_suffix(".jsonl").read_text(
            encoding="utf-8").splitlines()]
        [completed] = [row for row in rows if row["event"] == "case_finished"]
        [aborted] = [row for row in rows if row["event"] == "case_unfinished"]
        self.assertEqual((completed["id"], completed["outcome"]), ("test_interrupt.Cases.test_first", "passed"))
        self.assertEqual((aborted["id"], aborted["outcome"], aborted["seconds"]),
                         ("test_interrupt.Cases.test_interrupted", "aborted", None))
        self.assertIn("entered interrupted case", (path.parent / aborted["artifact"]).read_text(encoding="utf-8"))
        self.assertNotIn("entered pending case", process.stdout + process.stderr)
        counts = next(row for row in rows if row["event"] == "counts")
        self.assertEqual({key: counts[key] for key in ("started", "completed", "aborted", "never_started")},
                         {"started": 2, "completed": 1, "aborted": 1, "never_started": 1})
        self.assertEqual([row["event"] for row in rows[-2:]], ["interrupted", "finished"])

if __name__ == "__main__":
    unittest.main()

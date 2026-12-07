"""Archive one retained coverage run without collecting its neighbors."""

import json
from pathlib import Path
import subprocess
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.verify.tests.coverage_fixtures import REPORTS, TOOLS
from tools.verify.tests.test_coverage_report import RetainedCoverageFixture


class ArchiveCoverageTests(RetainedCoverageFixture, unittest.TestCase):
    def test_same_timestamp_reports_remain_readable_and_collector_selects_one_run(self):
        for name in REPORTS:
            (self.coverage / name).write_bytes(b"legacy shared report")
        attempts = []
        first_reports = {}
        for marker in (b"first counters", b"second counters"):
            code, output, run, stages = self.coverage_attempt(marker)
            self.assertEqual(code, 0, output)
            self.assertEqual(stages, ["test", "export", "summary"])
            self.assertTrue(run.name.startswith("run-2026-11-30_16-00-00-"), run.name)
            for name in REPORTS:
                self.assertIn(str(run / name), output)
                self.assertTrue((run / name).is_file(), name)
                if not attempts:
                    first_reports[name] = (run / name).read_bytes()
            attempts.append(run)
        first, second = attempts
        self.assertNotEqual(first, second)
        self.assertEqual((first / "current.profraw").read_bytes(), b"first counters")
        self.assertEqual((second / "current.profraw").read_bytes(), b"second counters")
        for name in REPORTS:
            self.assertEqual((first / name).read_bytes(), first_reports[name])
            self.assertEqual((self.coverage / name).read_bytes(), b"legacy shared report")

        destination = self.root / ".agent/task-archives/coverage-fixture/outputs"
        relative = second.relative_to(self.root)
        result = subprocess.run([sys.executable, "-B", str(TOOLS.parent / "artifacts/archive_task_outputs.py"),
                                 "--worktree", str(self.root), "--destination", str(destination),
                                 "--include", relative.as_posix()],
                                cwd=self.root, capture_output=True, text=True, encoding="utf-8", timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        files = {entry["source"] for entry in json.loads(result.stdout)["files"]}
        self.assertEqual(files, {path.relative_to(self.root).as_posix() for path in second.iterdir()})
        self.assertEqual((destination / relative / "current.profraw").read_bytes(), b"second counters")
        self.assertFalse((destination / first.relative_to(self.root)).exists())

"""Verify that skill checkers read the repository containing their scripts."""

from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILLS = Path(__file__).resolve().parents[1]


class RoadmapCheckerTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.scripts = self.root / "tools/skills"
        self.scripts.mkdir(parents=True)
        shutil.copyfile(SKILLS / "check_roadmap.py", self.scripts / "check_roadmap.py")

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    def run_checker(self, name, *args):
        return subprocess.run([sys.executable, "-B", str(self.scripts / name), *args],
                              cwd=self.scripts, capture_output=True, encoding="utf-8", timeout=15)

    def test_roadmap_checker_reports_completed_entries_in_its_repository(self):
        self.write("ROADMAP.md", "- [ ] Pending task\n")
        pending = self.run_checker("check_roadmap.py")
        self.assertEqual(pending.returncode, 0, pending.stdout + pending.stderr)
        self.write("ROADMAP.md", "- [x] Completed task\n")
        completed = self.run_checker("check_roadmap.py")
        self.assertEqual(completed.returncode, 1, completed.stdout + completed.stderr)
        self.assertIn("ROADMAP.md contains 1 completed task(s)", completed.stdout)

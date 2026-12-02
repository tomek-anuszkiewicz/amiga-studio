"""Verify that skill checkers read the repository containing their scripts."""

from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


SKILLS = Path(__file__).resolve().parents[2] / "skills"


class SkillCheckerTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.scripts = self.root / "tools/skills"
        self.scripts.mkdir(parents=True)
        for source in ("check_roadmap.py", "audit_semantic_sync.py"):
            shutil.copyfile(SKILLS / source, self.scripts / source)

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

    def test_semantic_checker_reports_a_register_offset_missing_from_its_repository(self):
        self.write("Obsidian/Amiga/Design/Custom Chip Register Ownership and Access Matrix.md",
                   "| $100 | `TEST` (D) | |\n")
        self.write("crates/config/src/registers.rs", "pub mod denise {\n"
                   "    pub const REGISTER_TEST: u16 = 0x102;\n"
                   "}\n")
        result = self.run_checker("audit_semantic_sync.py", "--semantic-sync")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("1 offsets verified vs registers.rs", result.stdout)
        self.assertIn("Offset $100 in markdown not found in registers.rs", result.stdout)

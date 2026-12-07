"""Verify that skill checkers read the repository containing their scripts."""

from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


VERIFY = Path(__file__).resolve().parents[1]


class SemanticSyncTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.scripts = self.root / "tools/verify"
        self.scripts.mkdir(parents=True)
        shutil.copyfile(VERIFY / "audit_semantic_sync.py", self.scripts / "audit_semantic_sync.py")

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    def run_checker(self, name, *args):
        return subprocess.run([sys.executable, "-B", str(self.scripts / name), *args],
                              cwd=self.scripts, capture_output=True, encoding="utf-8", timeout=15)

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

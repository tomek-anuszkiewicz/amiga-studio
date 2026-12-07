"""Check that generated verification timing data stays outside the language scan."""

import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from git_fixtures import restore_repository

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from tools.repository import git


class TimingReportScopeTests(unittest.TestCase):
    def test_ignored_report_is_outside_scan_and_both_authored_paths_are_checked(self):
        checks = Path(__file__).resolve().parents[1] / "check"
        with patch.object(sys, "path", [str(checks), *sys.path]):
            import check_english
        scope = json.loads(check_english.SCOPE_FILE.read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            restore_repository("empty", root)
            names = ("tests/authored.md", "tests/test-runtime-report.md")
            generated = ".agent/tmp/verification/diagnostics/attempt/test-runtime-report.md"
            for name in (*names, generated):
                target = root / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text("Example text.", encoding="utf-8")
            # The scanner must exclude the report even if it is present in the index.
            git(root, "add", "--force", "--", names[1], generated)
            with patch.object(check_english, "REPO_ROOT", root):
                self.assertEqual(check_english.repository_targets(scope), [root / name for name in names])

if __name__ == "__main__":
    unittest.main()

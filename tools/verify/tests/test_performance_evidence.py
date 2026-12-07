"""Check how FPS evidence identifies its source inputs."""

import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import performance_evidence


class PerformanceEvidenceTests(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(directory).resolve()

    def test_source_identity_excludes_only_the_current_untracked_command_log(self):
        active = self.root / "active.log"
        other = self.root / "other.log"

        def observe():
            with (
                patch.dict(os.environ, {performance_evidence.VERIFIER_LOG_PATH: str(active)}),
                patch.object(performance_evidence, "REPO_ROOT", self.root),
                patch.object(performance_evidence, "git", side_effect=[b"fixture", b"", b"active.log\0other.log\0"]),
            ):
                return performance_evidence.source_identity()

        active.write_bytes(b"first line")
        other.write_bytes(b"first change")
        original = observe()
        active.write_bytes(b"more lines")
        self.assertEqual(observe(), original)
        other.write_bytes(b"another change")
        self.assertNotEqual(observe(), original)

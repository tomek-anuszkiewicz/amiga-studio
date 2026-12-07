"""Check the receiver's project paths and worktree identities."""

import os
import sys
import unittest
from unittest.mock import patch

from capture_fixtures import CAPTURE
from capture_scenarios import ServiceFixture

sys.path.insert(0, str(CAPTURE))
from common.registration import CaptureError
from receiver.project import HostCheckouts, MountedProject


class MountedProjectTests(ServiceFixture, unittest.TestCase):
    def test_mounted_receiver_accepts_only_archive_and_separate_runtime_data_paths(self):
        service = self.load_installation()
        with patch("receiver.project.MOUNTED_PROJECT", self.primary), \
                patch("receiver.project.MOUNTED_AUTHORITY", service.authority), \
                patch("receiver.project.MOUNTED_RECEIVER_STATE", self.project.control), \
                patch("receiver.project.MOUNTED_COLLECTOR_OUTPUT", self.project.spool), \
                patch.dict(os.environ, {"CAPTURE_PROJECT_ID": self.project.identity}):
            mounted = MountedProject()
        self.assertEqual(mounted.control, self.project.control)
        self.assertEqual(mounted.spool, self.project.spool)
        mounted.authority = lambda: {"archive_ignored": True, "service_ignored": True}
        for path in (mounted.archive / "task/execution/otel/logs.jsonl",
                     mounted.control / "lineage-source.json", mounted.spool / "logs-ticket.jsonl"):
            mounted.require_ignored(path)
        for path in (service.root / "compose-settings.json", service.code / "receiver/receiver.py",
                     service.authority / "compose-authority.json", mounted.archive, mounted.control, mounted.spool):
            with self.subTest(path=path), self.assertRaisesRegex(CaptureError, "outside the ignored"):
                mounted.require_ignored(path)
        mounted.authority = lambda: {"archive_ignored": True}
        with self.assertRaisesRegex(CaptureError, "outside the ignored"):
            mounted.require_ignored(mounted.control / "lineage-source.json")


class HostCheckoutsTests(unittest.TestCase):
    def test_windows_common_directory_is_preserved_and_only_proven_worktrees_match(self):
        common = r"D:\Fixture\Primary\.git"
        checkouts = HostCheckouts(common, True, frozenset({r"d:\fixture\primary", r"d:\fixture\worktree"}))
        self.assertEqual(checkouts("d:/Fixture/Worktree"), common)
        self.assertEqual(checkouts("D:/FIXTURE/PRIMARY"), common)
        self.assertIsNone(checkouts(r"D:\AnotherClone\worktree"))
        self.assertIsNone(checkouts(r"D:\Fixture\Other\..\worktree"))
        self.assertIsNone(checkouts(r"D:\Fixture\worktree\unverified-repository"))

if __name__ == "__main__":
    unittest.main()

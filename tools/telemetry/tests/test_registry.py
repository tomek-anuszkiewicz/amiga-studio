"""Check service paths established by the capture project registry."""

import sys
import unittest

from capture_fixtures import CAPTURE
from capture_scenarios import ServiceFixture

sys.path.insert(0, str(CAPTURE))
from common.registration import CaptureError
from registry import Project


class RegistryProjectTests(ServiceFixture, unittest.TestCase):
    def test_native_receiver_state_cannot_overwrite_tracked_data(self):
        state = self.project.control / "tracked.json"
        with self.assertRaisesRegex(CaptureError, "Receiver state contains tracked files"):
            self.project.prepare()
        self.assertEqual(state.read_bytes(), b"preserved state\n")

    def test_invalid_saved_revision_is_rejected_before_selecting_runtime_paths(self):
        with self.assertRaisesRegex(CaptureError, "saved service revision is invalid"):
            Project(self.primary, self.primary)

if __name__ == "__main__":
    unittest.main()

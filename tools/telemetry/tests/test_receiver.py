"""Check which requests to the capture receiver can supply startup evidence."""

from email.message import Message
import sys
import unittest

from capture_fixtures import CAPTURE

sys.path.insert(0, str(CAPTURE))
from receiver.receiver import Receiver


class ReceiverTests(unittest.TestCase):
    def test_only_an_unambiguous_client_credential_can_supply_startup_evidence(self):
        receiver = object.__new__(Receiver)
        receiver.client_token = b"fixture-client"
        headers = Message()
        self.assertTrue(receiver.diagnostic(headers))
        headers.add_header("x-amiga-codex-capture", "fixture-client")
        self.assertFalse(receiver.diagnostic(headers))
        headers.add_header("X-Capture-Diagnostic", "1")
        self.assertTrue(receiver.diagnostic(headers))
        del headers["X-Capture-Diagnostic"]
        headers.add_header("x-amiga-codex-capture", "fixture-client")
        self.assertTrue(receiver.diagnostic(headers))

if __name__ == "__main__":
    unittest.main()

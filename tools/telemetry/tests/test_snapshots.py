"""Check the identity of saved capture service snapshots."""

import sys
import unittest

from capture_fixtures import CAPTURE, FLAT_FILES, FLAT_SNAPSHOT, PRE_REST_FILES, PRE_REST_SNAPSHOT, frozen_snapshot

sys.path.insert(0, str(CAPTURE))
from snapshots import service_config_id


class SnapshotTests(unittest.TestCase):
    def test_frozen_flat_snapshot_ids_use_the_original_settings_and_file_order(self):
        for archive, names, expected in (
            (FLAT_SNAPSHOT, FLAT_FILES, "f9cb75f4f5d75de550507ae2aa7e0a324ee46968324be0d1d21b2d586bbdee0d"),
            (PRE_REST_SNAPSHOT, PRE_REST_FILES, "9d4a1af1bebbfc856d0656231ee1a93801ce4ceca6f8d8136dcd83a316a64383"),
        ):
            with self.subTest(archive=archive.name):
                settings, contents = frozen_snapshot(archive, names)
                self.assertEqual(settings["config_id"], expected)
                self.assertEqual(service_config_id(settings, contents), expected)

if __name__ == "__main__":
    unittest.main()

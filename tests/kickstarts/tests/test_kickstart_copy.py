"""Fixed firmware must pass the manifest checks before it reaches a guest."""

from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock

REPOSITORY = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPOSITORY))
from tests.kickstarts.rom_checksum_fixture import ALTERED_ROM, EXPECTED_DIGEST, MATCHING_ROM, ROM_PATH, write_manifest


CHECKER = "tests/kickstarts/kickstart_copy.py"


class KickstartFixtureTests(unittest.TestCase):
    def setUp(self):
        temporary = self.enterContext(tempfile.TemporaryDirectory())
        self.checkout = Path(temporary) / "checkout"
        self.rom = self.checkout / ROM_PATH
        write_manifest(self.checkout)
        self.rom.write_bytes(MATCHING_ROM)
        for name in (CHECKER,):
            path = self.checkout / name
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(REPOSITORY / name, path)

    def prepare(self, args, launch, *, isolated=False):
        options = ["-E", "-S", "-X", "utf8"] if isolated else []
        result = subprocess.run([sys.executable, *options, *args], cwd=self.checkout,
                                capture_output=True, encoding="utf-8", timeout=30)
        if result.returncode == 0:
            launch()
        return result

    def test_reference_preparation_supplies_only_the_verified_copy(self):
        output = self.checkout / "reference.rom"
        launch = Mock(side_effect=lambda: self.assertEqual(output.read_bytes(), MATCHING_ROM))
        result = self.prepare([CHECKER, str(output)], launch)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(EXPECTED_DIGEST, result.stdout)
        launch.assert_called_once()

        self.rom.write_bytes(ALTERED_ROM)
        rejected = self.checkout / "rejected.rom"
        launch.reset_mock()
        result = self.prepare([CHECKER, str(rejected)], launch)
        self.assert_checksum_failure(result)
        self.assertFalse(rejected.exists())
        self.assertEqual(output.read_bytes(), MATCHING_ROM)
        launch.assert_not_called()

    def assert_checksum_failure(self, result):
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("SHA-256 checksum failed", result.stderr)
        self.assertIn(ROM_PATH.as_posix(), result.stderr)
        self.assertIn("tests/kickstarts/manifest.json", result.stderr)

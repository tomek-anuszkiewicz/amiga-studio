"""Exercise the acceptance rules for a completed Vigilante observation."""

from contextlib import redirect_stdout
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

REPOSITORY = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPOSITORY / "tests/e2e/vigilante"))
from test_vigilante import verify_checkpoint


class VigilanteCheckpointTests(unittest.TestCase):
    def test_requires_an_exact_paused_checkpoint_and_all_three_captures(self):
        captures = {
            "title-chip.bin": b"chip RAM",
            "title-slow.bin": b"slow RAM",
            "title.rgb": bytes((0x12, 0x34, 0x56)),
        }
        checkpoint = {"cck": 100, "field": 10, "instruction_pc": 256, "running": False}
        reference = {
            "checkpoint": checkpoint,
            "files": {name: {"bytes": len(data), "sha256": sha256(data).hexdigest()}
                      for name, data in captures.items()},
        }
        root = REPOSITORY / ".agent/tmp"
        root.mkdir(parents=True, exist_ok=True)
        with TemporaryDirectory(dir=root) as temporary, redirect_stdout(StringIO()):
            directory = Path(temporary)
            metadata = directory / "checkpoint.json"
            metadata.write_text(json.dumps(checkpoint), encoding="utf-8")
            for name, data in captures.items():
                (directory / name).write_bytes(data)
            verify_checkpoint(directory, reference)

            metadata.write_text(json.dumps({**checkpoint, "running": True}), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "paused checkpoint differs"):
                verify_checkpoint(directory, reference)
            metadata.write_text(json.dumps(checkpoint), encoding="utf-8")

            for name, data in captures.items():
                path = directory / name
                for wrong in (data[1:], bytes((data[0] ^ 1,)) + data[1:]):
                    with self.subTest(capture=name, length=len(wrong)):
                        path.write_bytes(wrong)
                        with self.assertRaisesRegex(ValueError, f"{name} differs"):
                            verify_checkpoint(directory, reference)
                path.unlink()
                with self.subTest(missing=name), self.assertRaises(FileNotFoundError):
                    verify_checkpoint(directory, reference)
                path.write_bytes(data)

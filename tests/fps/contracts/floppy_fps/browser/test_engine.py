"""Exercise the build settings and artifact of the browser floppy engine."""

import hashlib
from pathlib import Path
import sys
import tempfile
import tomllib
import unittest

from fps import execution


class FpsBuildTests(unittest.TestCase):
    def test_wasm_floppy_worker_build_selects_its_own_example_and_artifact(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            dist = root / "worker"
            module = b"compiled floppy Wasm"

            def build(args, *, env, **options):
                self.assertEqual(args, [sys.executable, str(root / "tools/web.py"), "build", "--engine-config",
                                        str(dist.with_suffix(".toml")), "--engine-example", "floppy_fps_wasm",
                                        "--output", str(dist)])
                self.assertNotIn("TRUNK_BUILD_EXAMPLE", env)
                self.assertNotIn("TRUNK_BUILD_FEATURES", env)
                self.assertTrue(options["windows_process_tree"])
                self.assertTrue(options["build_wasm"])
                config = tomllib.loads(Path(args[4]).read_text(encoding="utf-8"))
                self.assertEqual(config["build"], {
                    "target": (root / "tests/fps/floppy_fps/benchmark/browser/floppy.html").as_posix(),
                    "filehash": False,
                    "inject_scripts": False,
                })
                dist.mkdir()
                (dist / "machine_loop_bg.wasm").write_bytes(module)

            digest = execution.web_build(dist, execution.WEB_FLOPPY, root=root, execute=build)
            self.assertEqual(digest, hashlib.sha256(module).hexdigest())

"""Exercise browser Game boot input routes and rendering checks."""

import json
import os
import sys
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from kickstarts.rom_checksum_fixture import MATCHING_ROM
from fps import execution
from fps.mixed_load_fps.browser import game

from ..fixtures import game_run


class MixedLoadFpsTests(unittest.TestCase):
    def test_build_uses_one_library_game_and_verifies_the_receipt(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        adf = root / "mixed_load_fps.adf"
        adf.write_bytes(b"fixture disk")
        dist = root / "dist"
        dist.mkdir()
        (dist / "index.wasm").write_bytes(b"fixture Wasm")
        for changed in (None, "game_id", "rom_sha256", "disks", "start_states", "module_sha256"):
            with self.subTest(changed=changed):
                def build(args, *, env, **options):
                    self.assertEqual(args[:3], [sys.executable, str(root / "tools/web.py"), "build"])
                    game = Path(args[3])
                    self.assertEqual(args[4:9], ["--output", str(dist), "--features", "fps-benchmark", "--receipt"])
                    self.assertEqual({name for name in env if name.startswith("TRUNK_")},
                                     {"TRUNK_SKIP_VERSION_CHECK"})
                    self.assertTrue(options["windows_process_tree"])
                    self.assertTrue(options["build_wasm"])
                    manifest = json.loads((game / "game.json").read_bytes())
                    disk = {"id": execution.BROWSER_DF0_ID, "filename": adf.name, "allow_writing": False}
                    self.assertEqual(manifest["disks"], [disk])
                    self.assertEqual(manifest["id"], "mx-fps-04")
                    self.assertEqual(manifest["mounted"], [disk["id"], None, None, None])
                    self.assertEqual(manifest["start_states"], [])
                    self.assertEqual((game / "disks" / adf.name).read_bytes(), adf.read_bytes())
                    library = game.parent
                    catalog = json.loads((library / "configurations.json").read_bytes())
                    profile, = catalog["configurations"]
                    self.assertEqual(profile["id"], manifest["configuration"])
                    self.assertEqual((profile["preset"], profile["video"], profile["drives"]),
                                     ("Standard1Mb", "Pal", [True, False, False, False]))
                    rom = library / profile["rom"]
                    self.assertEqual(rom.read_bytes(), MATCHING_ROM)
                    receipt = {
                        "game_id": manifest["id"], "rom_sha256": execution.sha256(rom),
                        "disks": [{"id": disk["id"], "filename": adf.name, "sha256": execution.sha256(adf)}],
                        "start_states": [],
                        "module_sha256": execution.sha256(dist / "index.wasm"),
                    }
                    if changed:
                        receipt[changed] = "incorrect"
                    Path(args[9]).write_text(json.dumps(receipt), encoding="utf-8")

                with patch.dict(os.environ, {"TRUNK_CONFIG": "other", "TRUNK_BUILD_DIST": "other",
                                             "TRUNK_BUILD_EXAMPLE": "other", "TRUNK_BUILD_ALL_FEATURES": "true"}):
                    if changed:
                        with self.assertRaisesRegex(ValueError, "package receipt"):
                            execution.build_browser_game(dist, "MX-FPS-04", adf, MATCHING_ROM,
                                                         root=root, writable=False, execute=build)
                    else:
                        self.assertEqual(execution.build_browser_game(
                            dist, "MX-FPS-04", adf, MATCHING_ROM, root=root, writable=False, execute=build,
                        ), dist)
                self.assertEqual(list(root.glob("library-*")), [])

    def test_browser_game_checks_webgl_without_querying_adapter_or_refresh_rate(self):
        sample = game_run()
        sample["renderer"] = "Glow WebGL"
        page = Mock()
        page.evaluate.side_effect = [False, json.dumps(sample), 1]

        def load(url, **_):
            handlers = dict(call.args for call in page.on.call_args_list)
            handlers["worker"](Mock(url=url + "machine_worker.js"))

        page.goto.side_effect = load
        report = game.browser_game("http://localhost/", page, "mx-fps-04")
        self.assertEqual(report, {**sample, "browser_device_scale_factor": 1})
        page.route.assert_not_called()
        page.bring_to_front.assert_not_called()
        page.wait_for_function.assert_called_once()
        wait = page.wait_for_function.call_args.args[0]
        self.assertNotIn("window.amigaGameFpsLostFocus", wait)
        self.assertIn("window.amigaGameFpsInput", wait)
        scripts = [call.args[0] for call in page.add_init_script.call_args_list]
        self.assertIn('window.amigaGameFpsGame = "mx-fps-04"', scripts[0])
        self.assertIn("window.amigaGameFpsPeak = true", scripts[1])
        self.assertEqual(len(scripts), 2)
        self.assertIn("event.isTrusted && window.amigaGameFpsArmed", scripts[1])
        renderer_script = page.evaluate.call_args.args[0]
        self.assertIn("getContext('webgl2')", renderer_script)
        self.assertIn("if (!gl) throw", renderer_script)
        self.assertNotIn("getExtension", renderer_script)
        self.assertNotIn("getParameter", renderer_script)
        self.assertNotIn("requestAnimationFrame", renderer_script)

    def test_browser_game_rejects_delivered_input(self):
        page = Mock()
        page.evaluate.return_value = True
        with self.assertRaisesRegex(RuntimeError, "received input"):
            game.browser_game("http://localhost/", page, "mx-fps-04")
        page.evaluate.assert_called_once_with("Boolean(window.amigaGameFpsInput)")

"""Exercise browser Game boot input routes and rendering checks."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from kickstarts.synthetic_rom import MATCHING_ROM, ROM_PATH
from fps.mixed_load_fps.browser import game

from ..fixtures import game_run


class MixedLoadFpsTests(unittest.TestCase):
    def test_browser_receives_boot_inputs_via_private_page_routes(self):
        directory = self.enterContext(tempfile.TemporaryDirectory())
        disk = Path(directory) / "scene.adf"
        rom_bytes = b"test ROM"
        disk.write_bytes(b"test disk")
        page = Mock()
        url = "http://127.0.0.1:48100/"
        game.install_browser_media(page, url, rom_bytes, disk)
        handlers = dict(call.args for call in page.route.call_args_list)
        self.assertEqual(set(handlers), {url + "game-fps-input/rom", url + "game-fps-input/disk"})
        for label, expected in (("rom", b"test ROM"), ("disk", b"test disk")):
            route = Mock()
            handlers[url + "game-fps-input/" + label](route)
            route.fulfill.assert_called_once_with(body=expected, content_type="application/octet-stream",
                                                  headers={"cache-control": "no-store"})
        script = page.add_init_script.call_args.args[0]
        self.assertIn("window.amigaGameFpsMedia", script)
        self.assertIn("game-fps-input/rom", script)
        self.assertIn("game-fps-input/disk", script)
        self.assertNotIn(ROM_PATH.name, script)
        self.assertNotIn("test ROM", script)

    def test_browser_game_checks_webgl_without_querying_adapter_or_refresh_rate(self):
        sample = game_run()
        sample["renderer"] = "Glow WebGL"
        browser, page = Mock(), Mock()
        browser.new_page.return_value = page
        page.evaluate.side_effect = [False, False, json.dumps(sample), None]

        def load(url, **_):
            handlers = dict(call.args for call in page.on.call_args_list)
            handlers["worker"](Mock(url=url + "machine_worker.js"))

        page.goto.side_effect = load
        with patch.object(game, "install_browser_media"):
            report = game.browser_game("http://localhost/", browser, MATCHING_ROM, Path("scene.adf"))
        self.assertEqual(report, sample)
        page.bring_to_front.assert_called_once_with()
        page.wait_for_function.assert_called_once()
        wait = page.wait_for_function.call_args.args[0]
        self.assertIn("window.amigaGameFpsLostFocus", wait)
        self.assertIn("window.amigaGameFpsInput", wait)
        scripts = [call.args[0] for call in page.add_init_script.call_args_list]
        self.assertIn("window.amigaGameFpsPeak = true", scripts[0])
        self.assertIn("document.hidden", scripts[1])
        renderer_script = page.evaluate.call_args.args[0]
        self.assertIn("getContext('webgl2')", renderer_script)
        self.assertIn("if (!gl) throw", renderer_script)
        self.assertNotIn("getExtension", renderer_script)
        self.assertNotIn("getParameter", renderer_script)
        self.assertNotIn("requestAnimationFrame", renderer_script)
        page.close.assert_called_once_with()

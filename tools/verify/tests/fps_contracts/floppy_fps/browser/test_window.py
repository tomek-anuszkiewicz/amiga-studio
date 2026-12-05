"""Exercise floppy Game launch and disk publication in the browser."""

from contextlib import nullcontext, redirect_stdout
from io import StringIO
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from fps import execution
from fps.floppy_fps import suite as fps
from fps.floppy_fps.browser import window, windowless
from fps.floppy_fps.browser.window import count_closed_writes

from ..fixtures import case_observations, compatibility


class FloppyFpsTests(unittest.TestCase):
    def test_browser_game_selection_starts_no_floppy_worker(self):
        case = "FL-FPS-04"
        source = {"revision": "test"}
        settings = compatibility(case)
        reference = {case: {"compatibility": settings, "reference_fps": 100}}

        def measure_game(selected, row, *_):
            self.assertEqual(selected, case)
            row.update(compatibility=settings, fps=100, observations=case_observations(case, 100))

        with (tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO()),
              patch.object(fps, "source_identity", return_value=source),
              patch.object(fps, "reference_data", return_value=reference),
              patch.object(fps, "wasm_build_settings", return_value={}),
              patch.object(fps, "optional_path", return_value=None),
              patch.object(fps, "read_kickstart", return_value=b"synthetic ROM"),
              patch.object(windowless, "browser_worker") as worker,
              patch.object(fps, "measure_browser", side_effect=measure_game) as game):
            rows = fps.measure_cases([case], Path(temporary), source, platform="browser")

        self.assertEqual(rows[case]["verdict"], "passed")
        game.assert_called_once()
        worker.assert_not_called()

    def test_browser_game_write_requires_publication_report_and_matching_disposable_file(self):
        case = "FL-FPS-08"
        raw = case_observations(case, 100)
        pristine = bytes(901120)
        scratch = bytes((index % 256) ^ 0xA5 for index in range(512))
        start, end = 21 * 512, 22 * 512
        rom_bytes = b"checked Kickstart"
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            rom = root / "checked.rom"
            rom.write_bytes(rom_bytes)
            adf = root / "write.adf"
            adf.write_bytes(pristine)
            (root / "write.bin").write_bytes(b"fixture")
            playwright = SimpleNamespace(chromium=Mock())
            for permission, writer_closes, published, change, error in (
                ("denied", 1, True, None, "did not receive read and write permission"),
                ("granted", 0, True, None, "expected exclusive ADF writer closes"),
                ("granted", 1, False, None, "confirm completed write publication"),
                ("granted", 1, True, end - 1, "all 512 expected scratch bytes"),
                ("granted", 1, True, end, "outside the floppy scratch sector"),
                ("granted", 1, True, None, None),
            ):
                def game(url, chromium, executable, rom_path, disposable, name):
                    self.assertEqual(url, "http://localhost/")
                    self.assertIs(chromium, playwright.chromium)
                    self.assertIsNone(executable)
                    self.assertEqual(rom_path.read_bytes(), rom_bytes)
                    self.assertEqual(disposable.read_bytes(), pristine)
                    self.assertNotEqual(disposable, adf)
                    self.assertEqual(name, "write")
                    disk = bytearray(pristine[:start] + scratch + pristine[end:])
                    if change is not None:
                        disk[change] ^= 1
                    disposable.write_bytes(disk)
                    return {**raw, "write_flushed": published, "browser_file": {
                        "permission": permission, "exclusive_writes_closed": writer_closes,
                    }}, "fixture browser", 1

                with self.subTest(permission=permission, writer_closes=writer_closes,
                                  published=published, changed_byte=change):
                    directory = root / f"{permission}-{writer_closes}-{published}-{change}"
                    directory.mkdir()
                    artifacts = Mock()
                    artifacts.web.return_value = (root / "dist", "wasm digest")
                    modules = {
                        "playwright.sync_api": SimpleNamespace(sync_playwright=lambda: nullcontext(playwright)),
                    }
                    row = {}
                    with (patch.dict(sys.modules, modules),
                          patch.object(window, "browser_floppy_game", side_effect=game),
                          patch.object(fps, "FIXTURES", root),
                          patch.object(window, "distribution_server", return_value=lambda _: nullcontext("http://localhost/")),
                          patch.object(execution.importlib.metadata, "version", return_value="fixture Playwright")):
                        arguments = (case, row, directory, {}, artifacts, None, rom)
                        if error:
                            with self.assertRaisesRegex(ValueError, error):
                                fps.measure_browser(*arguments)
                            self.assertNotIn("scratch_matches", row)
                        else:
                            fps.measure_browser(*arguments)
                            self.assertTrue(row["scratch_matches"])
                            self.assertEqual(row["fps"], 100)
                            self.assertEqual(row["artifact_sha256"], "wasm digest")
                            self.assertEqual(row["compatibility"]["platform"], "browser")
                            self.assertEqual(row["compatibility"]["browser"]["version"], "fixture browser")
                            self.assertEqual(row["compatibility"]["browser"]["device_scale_factor"], 1)
                            self.assertNotIn("host", row["compatibility"])
                    self.assertEqual(adf.read_bytes(), pristine)


class BrowserFloppyWriteTests(unittest.TestCase):
    def test_write_evidence_requires_exclusive_writers_and_successful_closes(self):
        complete = {
            "writerModes": ["exclusive", "exclusive"],
            "events": [
                ["read", "write.adf"],
                ["closing", "write.adf"],
                ["committed", "write.adf"],
                ["closing", "write.adf"],
                ["committed", "write.adf"],
            ],
        }
        self.assertEqual(count_closed_writes(complete), 2)
        with self.assertRaisesRegex(ValueError, "unfinished or failed"):
            count_closed_writes({**complete, "events": complete["events"][:-1]})
        with self.assertRaisesRegex(ValueError, "exclusive writer"):
            count_closed_writes({**complete, "writerModes": ["exclusive", "siloed"]})
        self.assertEqual(count_closed_writes({"events": [["read", "read.adf"]]}), 0)

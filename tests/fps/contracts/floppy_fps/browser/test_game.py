"""Exercise floppy Game launch and disk publication in the browser."""

from contextlib import nullcontext
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from contracts.fixtures import case, prepared_with
from fps import execution, peak
from fps.floppy_fps import suite
from fps.floppy_fps.browser import engine, game
from fps.floppy_fps.browser.game import count_closed_writes

from ..fixtures import PRISTINE, case_observations


class FloppyFpsTests(unittest.TestCase):
    def test_browser_game_write_requires_publication_report_and_matching_disposable_file(self):
        item = case("FL-FPS-08")
        raw = case_observations(item.id, 100)
        pristine = PRISTINE
        start = suite.SCRATCH_OFFSET
        end = start + suite.SECTOR_BYTES
        rom_bytes = b"checked Kickstart"
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        adf = root / "write.adf"
        adf.write_bytes(pristine)
        playwright = SimpleNamespace(chromium=Mock())
        modules = {"playwright.sync_api": SimpleNamespace(sync_playwright=lambda: nullcontext(playwright))}
        for permission, writer_closes, published, change, error in (
            ("denied", 1, True, None, "did not receive read and write permission"),
            ("granted", 0, True, None, "expected exclusive ADF writer"),
            ("granted", 1, False, None, "confirm completed write publication"),
            ("granted", 1, True, end - 1, "all 512 expected scratch bytes"),
            ("granted", 1, True, end, "outside the floppy scratch sector"),
            ("granted", 1, True, None, None),
        ):
            directory = root / f"{permission}-{writer_closes}-{published}-{change}"
            directory.mkdir()
            disposable = directory / adf.name
            disposable.write_bytes(pristine)
            prepared = prepared_with((item,), directory)
            prepared.settings = execution.Settings(root / "checked.rom", None, rom_bytes)
            inputs = prepared.evidence_inputs(item)
            inputs["workload"] = {"adf_sha256": execution.sha256(adf)}
            prepared.setups[item] = peak.CaseSetup(root / "dist", adf, disposable, inputs)

            def measure(url, chromium, executable, rom_path, media, name):
                self.assertEqual(url, "http://localhost/")
                self.assertIs(chromium, playwright.chromium)
                self.assertIsNone(executable)
                self.assertEqual(rom_path.read_bytes(), rom_bytes)
                self.assertEqual(media, disposable)
                self.assertEqual(media.read_bytes(), pristine)
                self.assertEqual(name, "write")
                disk = bytearray(pristine[:start] + suite.WRITE_PATTERN + pristine[end:])
                if change is not None:
                    disk[change] ^= 1
                media.write_bytes(disk)
                return {**raw, "write_flushed": published, "browser_file": {
                    "permission": permission, "exclusive_writes_closed": writer_closes,
                }}, "fixture-browser", 1

            with (self.subTest(permission=permission, writer_closes=writer_closes, published=published, changed_byte=change),
                  patch.dict(sys.modules, modules),
                  patch.object(prepared, "verify_inputs"),
                  patch.object(game, "browser_floppy_game", side_effect=measure) as launch,
                  patch.object(engine, "measure") as worker,
                  patch.object(execution, "distribution_server",
                               return_value=lambda _: nullcontext("http://localhost/"))):
                row = prepared.run_case(item)
                launch.assert_called_once()
                worker.assert_not_called()
                if error:
                    self.assertEqual(row["verdict"], "failed")
                    self.assertIn(error, row["reason"])
                    self.assertIsNone(row["peak"])
                else:
                    self.assertEqual(row["verdict"], "measured", row["reason"])
                    self.assertEqual(row["peak"]["fps"], 100)
                    self.assertEqual(row["inputs"]["browser"]["version"], "fixture-browser")
                    self.assertEqual(row["runtime"]["browser_device_scale_factor"], 1)
                    self.assertNotIn("host", row["inputs"])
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
            count_closed_writes({**complete, "events": [["read", "write.adf"], ["closing", "write.adf"]]})
        with self.assertRaisesRegex(ValueError, "exclusive writer"):
            count_closed_writes({**complete, "writerModes": ["exclusive", "siloed"]})
        self.assertEqual(count_closed_writes({"events": [["read", "read.adf"]]}), 0)

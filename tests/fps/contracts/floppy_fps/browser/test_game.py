"""Exercise the browser Game launch and independent disk checks."""

from contextlib import nullcontext
import hashlib
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

from contracts.fixtures import case, prepared_with
from fps import execution, game_browser, observations, peak
from fps.floppy_fps import suite
from fps.floppy_fps.browser import engine, game

from ..fixtures import PRISTINE, case_observations


class FloppyFpsTests(unittest.TestCase):
    def test_browser_game_requires_packaged_launch_and_independent_disk_observation(self):
        for case_id, filename in (("FL-FPS-04", "read.adf"), ("FL-FPS-08", "write.adf")):
            item = case(case_id)
            root = Path(self.enterContext(tempfile.TemporaryDirectory()))
            adf = root / filename
            adf.write_bytes(PRISTINE)
            playwright = SimpleNamespace(chromium=Mock())
            modules = {"playwright.sync_api": SimpleNamespace(sync_playwright=lambda: nullcontext(playwright))}
            prepared = prepared_with((item,), root)
            raw = case_observations(case_id, 100)
            inputs = prepared.evidence_inputs(item)
            inputs["workload"] = {
                "game_id": case_id.lower(), "df0": execution.BROWSER_DF0_ID,
                "storage": execution.BROWSER_DISK_STORAGE, "adf_sha256": execution.sha256(adf),
                "rom_sha256": hashlib.sha256(b"fixture ROM").hexdigest(),
            }
            prepared.setups[item] = peak.CaseSetup(root / "dist", adf, None, inputs)
            page = Mock()

            for change, error in (
                ({"package_boot": {**raw["package_boot"], "write_access": False}}, "expected package"),
                ({"package_boot": {**raw["package_boot"], "disk_id": "wrong-disk"}}, "expected package"),
                ({"boot_mode": "manual-setup-df0"}, "expected package"),
                ({"generation": 3}, "expected package"),
                ({"reopened_adf": None}, "independently reopen"),
                ({}, None),
            ):
                with (self.subTest(case=case_id, change=change), patch.dict(sys.modules, modules),
                      patch.object(prepared, "verify_inputs"),
                      patch.object(game_browser, "background_game",
                                   return_value=nullcontext((page, "fixture-browser"))) as background,
                      patch.object(game, "browser_floppy_game", return_value=raw | change) as launch,
                      patch.object(engine, "measure") as worker,
                      patch.object(execution, "distribution_server",
                                   return_value=lambda _: nullcontext("http://localhost/"))):
                    row = prepared.run_case(item)
                background.assert_called_once_with(playwright.chromium, None, root, floppy=True)
                launch.assert_called_once_with("http://localhost/", page, case_id.lower(), item.workload, PRISTINE)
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
                self.assertEqual(adf.read_bytes(), PRISTINE)

    def test_probe_uses_a_fresh_same_origin_document_and_read_only_transaction(self):
        probe = Mock()
        probe.evaluate.return_value = None
        url = "http://127.0.0.1:48900/"
        disk_id = execution.BROWSER_DF0_ID
        self.assertIsNone(game.reopen_disk(probe, url, "fl-fps-04", disk_id, len(PRISTINE)))
        self.assertEqual(probe.route.call_args.args[0], url + "fps-storage-observation")
        probe.goto.assert_called_once_with(url + "fps-storage-observation")
        script, arguments = probe.evaluate.call_args.args
        self.assertEqual(arguments, {"gameId": "fl-fps-04", "diskId": disk_id, "expectedLength": len(PRISTINE)})
        for expected in ("indexedDB.open('amiga-player', 1)", "db.transaction('disks', 'readonly')",
                         ".get([gameId, diskId])", "transaction.oncomplete", "db.close()"):
            self.assertIn(expected, script)
        probe.bring_to_front.assert_not_called()

    def test_full_image_checks_reject_missing_commit_wrong_revision_and_any_changed_byte(self):
        base = hashlib.sha256(PRISTINE).hexdigest()
        start = suite.SCRATCH_OFFSET
        end = start + suite.SECTOR_BYTES
        written = PRISTINE[:start] + suite.WRITE_PATTERN + PRISTINE[end:]
        complete = {"base": base, "revision": 2, "request": "fixture transaction", "bytes": written}
        self.assertEqual(game.check_reopened_adf("write", PRISTINE, None, complete, base), {
            "source": "indexeddb", "revision": 2, "adf": observations.disk_observations(written),
        })
        self.assertEqual(game.check_reopened_adf("read", PRISTINE, PRISTINE, None, base), {
            "source": "package", "adf": observations.disk_observations(PRISTINE),
        })
        for record, error in (
            (None, "No committed"),
            ({**complete, "revision": 0}, "committed revision"),
            ({**complete, "request": ""}, "committed revision"),
            ({**complete, "base": "old base"}, "wrong base"),
            ({**complete, "bytes": written[:-1]}, "expected full scratch"),
        ):
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                game.check_reopened_adf("write", PRISTINE, None, record, base)
        for changed in (0, start, end - 1, end, len(PRISTINE) - 1):
            damaged = bytearray(written)
            damaged[changed] ^= 1
            with self.subTest(offset=changed), self.assertRaisesRegex(ValueError, "expected full scratch"):
                game.check_reopened_adf("write", PRISTINE, None, {**complete, "bytes": damaged}, base)
        with self.assertRaisesRegex(ValueError, "read workload unexpectedly published"):
            game.check_reopened_adf("read", PRISTINE, PRISTINE, complete, base)
        with self.assertRaisesRegex(ValueError, "differs from the original"):
            game.check_reopened_adf("read", PRISTINE, PRISTINE[:-1] + bytes([1]), None, base)

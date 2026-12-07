"""Check that FPS observations establish the expected guest work."""

from copy import deepcopy
import unittest

import contracts
from fps import execution, observations, peak as runner_peak
from contracts.fixtures import case, floppy_game_write, mixed_engine, mixed_game


class FpsObservationTests(unittest.TestCase):
    def test_mixed_engine_comparison_uses_equal_work_rather_than_terminal_field_count(self):
        native, browser = mixed_engine(), mixed_engine(rate=110)
        self.assertEqual(observations.validate(runner_peak.MIXED_NATIVE, native)[0]["observed_fields"], 2400)
        self.assertEqual(observations.validate(runner_peak.MIXED_BROWSER, browser)[0]["observed_fields"], 2640)
        observations.verify_matching_work(native, browser)
        for key in ("emulated_ccks", "width", "height", "pc", "guest"):
            with self.subTest(key=key):
                bad = deepcopy(browser)
                bad["checkpoint"][key] = "mismatch"
                with self.assertRaisesRegex(ValueError, key):
                    observations.verify_matching_work(native, bad)

    def test_game_rejects_focus_input_and_the_peak_cap(self):
        browser = case("MX-FPS-04")
        raw = mixed_game(120)
        self.assertEqual(observations.validate(browser, raw)[0]["fps"], 120.0)
        for reason in ("Browser Game lost focus", "Browser Game received input"):
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                observations.validate(browser, {**raw, "error": reason})
        with self.assertRaisesRegex(ValueError, "190"):
            observations.validate(browser, mixed_game(190))
        native = case("MX-FPS-02")
        raw.update(sample=None, boot_mode=execution.NATIVE_LIBRARY_BOOT_MODE,
                   interruption={"event": "pointer_moved", "stage": "warmup"})
        with self.assertRaisesRegex(InterruptedError, "pointer_moved during warmup"):
            observations.validate(native, raw)

    def test_browser_game_write_requires_publication_and_correct_disk_in_both_halves(self):
        item = case("FL-FPS-08")
        pristine = bytes(880 * 1024)
        raw = floppy_game_write(pristine)
        self.assertEqual(observations.validate(item, raw, pristine)[0]["fps"], 100.0)
        invalid = (
            (("sample", "midpoint", "guest", "transfers"), 3, "did not advance in both halves"),
            (("sample", "end", "guest", "transfers"), 30, "did not advance in both halves"),
            (("sample", "midpoint", "guest", "fault"), 1, "recorded a fault"),
            (("sample", "midpoint", "field"), 1281, "do not match"),
            (("write_flushed",), False, "publication"),
            (("reopened_adf", "revision"), 0, "committed IndexedDB ADF revision"),
            (("reopened_adf", "adf", "scratch_sha256"), "bad", "512 expected scratch bytes"),
            (("reopened_adf", "adf", "prefix_sha256"), "bad", "outside the floppy scratch sector"),
        )
        for path, value, reason in invalid:
            with self.subTest(path=path):
                bad = deepcopy(raw)
                location = bad
                for key in path[:-1]:
                    location = location[key]
                location[path[-1]] = value
                with self.assertRaisesRegex(ValueError, reason):
                    observations.validate(item, bad, pristine)

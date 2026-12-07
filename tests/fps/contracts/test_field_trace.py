"""Check peak FPS measured from completed field timestamps."""

from copy import deepcopy
import unittest

import contracts
from fps import field_trace

NS = field_trace.SECOND_NS


class FieldTraceTests(unittest.TestCase):
    def test_first_complete_window_and_overshoot(self):
        before = [0, 450, 630, 810, 990, 1170, 1350, 1470, 1800]
        times = before + list(range(2800, 24000, 1000)) + [24001]
        points = [[index, milliseconds * 1_000_000] for index, milliseconds in enumerate(times)]
        peak = field_trace.peak(points)
        self.assertEqual((peak["start_field"], peak["end_field"]), (1, 7))
        self.assertEqual((peak["start_ns"], peak["end_ns"]), (450_000_000, 1_470_000_000))
        self.assertEqual(peak["fields"], 6)
        self.assertAlmostEqual(peak["fps"], 6 / 1.02, places=14)
        self.assertEqual(peak["observed_ns"], 24_001_000_000)

    def test_inclusive_end_and_excluded_partial_tail(self):
        seconds = [0, 4, 8, 12, 16, 20, 23, 23.2, 23.4, 23.6, 23.8, 24]
        points = [[index, round(value * NS)] for index, value in enumerate(seconds)]
        self.assertEqual(field_trace.peak(points)["end_ns"], 24 * NS)
        self.assertEqual(field_trace.peak(points)["fields"], 5)
        points[-1][1] += 1
        self.assertLess(field_trace.peak(points)["end_ns"], 24 * NS)
        with self.assertRaisesRegex(ValueError, "ended before"):
            field_trace.peak(points[:-1])
        with self.assertRaisesRegex(ValueError, "no full"):
            field_trace.peak([[0, 0], [1, NS // 2], [2, 25 * NS]])
        bad = deepcopy(points)
        del bad[1]
        with self.assertRaisesRegex(ValueError, "skips a completed field"):
            field_trace.peak(bad)

"""Check the FPS case catalog and selection filters."""

from itertools import product
import unittest

from contracts.fixtures import FPS_CASES, case
from fps import selection


class FpsSelectionTests(unittest.TestCase):
    def test_selects_all_groups_platforms_and_suites_in_catalogue_order(self):
        for suite, group, platform in product(selection.SUITES, (None, *selection.GROUPS), selection.PLATFORMS):
            with self.subTest(suite=suite, group=group, platform=platform):
                expected = tuple((case_id, host, workload) for owner, case_id, host, role, workload in FPS_CASES
                                 if suite in ("all", owner) and group in (None, role) and platform in ("all", host))
                cases = selection.select_cases(suite, group, platform)
                self.assertEqual(tuple((item.id, item.platform, item.workload) for item in cases), expected)

    def test_exact_case_rejects_an_opposing_platform_or_suite(self):
        for suite, case_id, platform, _, _ in FPS_CASES:
            with self.subTest(case=case_id):
                self.assertEqual(selection.select_cases(suite, case_id), (case(case_id),))
                other = "native" if platform == "browser" else "browser"
                with self.assertRaisesRegex(ValueError, f"has no {other} cases"):
                    selection.select_cases(suite, case_id, other)
                other_suite = selection.FLOPPY_FPS if suite == selection.MIXED_LOAD_FPS else selection.MIXED_LOAD_FPS
                with self.assertRaisesRegex(ValueError, f"Unknown FPS case or group '{case_id}'"):
                    selection.select_cases(other_suite, case_id)

    def test_inventory_contains_all_cases_once_in_the_published_order(self):
        actual = [(row.suite, row.id, row.platform, row.group, row.workload) for row in selection.CASES]
        expected = list(FPS_CASES)
        self.assertEqual(actual, expected)
        self.assertEqual(len(set(actual)), 18)

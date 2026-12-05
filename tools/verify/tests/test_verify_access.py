"""Contracts for the shared verifier entry points."""

from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from cli import parse_args
from commands import select_phases
import verify


class PublicAccessTests(unittest.TestCase):
    def test_bench_fps_and_test_fps_select_the_same_jobs(self):
        results = Path("fps-diagnostic-results")
        for words in (
            ["mixed_load_fps", "engine"],
            ["floppy_fps", "game", "--platform", "browser"],
            ["FL-FPS-13", "engine", "--platform", "native"],
            ["all", "all", "--platform", "all"],
        ):
            with self.subTest(words=words):
                _, bench = parse_args(["runner", "bench", "fps", *words, "--plan"])
                _, test = parse_args(["test", "fps", *words, "--plan"])
                self.assertEqual(select_phases(bench, results_dir=results),
                                 select_phases(test, results_dir=results))

    def test_direct_launcher_options_stay_after_the_separator(self):
        _, args = parse_args(["runner", "python", "--plan", "--", "--workers", "2"])
        self.assertTrue(args.plan)
        self.assertEqual(args.words, ["--", "--workers", "2"])
        self.assertEqual(args.log_level, "full")

    def test_native_help_keeps_the_parent_invocation(self):
        with patch.object(verify, "run_reported", return_value=0) as reported:
            self.assertEqual(verify.main(["runner", "python", "--", "--help"]), 0)
        reported.assert_called_once()

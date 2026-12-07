"""Check Verify's FPS command selection and dispatch."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import os
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

from cli import parse_args
from commands import select_phases
from fps import runner
import verify


ROOT = Path(__file__).resolve().parents[3]
MIXED_CASES = (
    ("MX-FPS-01", "native", "engine"),
    ("MX-FPS-02", "native", "game"),
    ("MX-FPS-03", "browser", "engine"),
    ("MX-FPS-04", "browser", "game"),
)


def selected_command(words, results=None):
    _, args = parse_args(words)
    _, group = select_phases(args, results_dir=results)[0]
    _, command, _ = group[0]
    return command[2:]


def cases_in(call):
    return tuple((item.id, item.platform, item.group) for item in call.args[0])


class VerifyFpsRoutingTests(unittest.TestCase):
    def test_inventory_runs_in_a_fresh_process(self):
        env = {name: value for name, value in os.environ.items() if name.upper() != "PYTHONPATH"}
        command = [sys.executable, "-B", "tools/verify/verify.py", "bench", "fps", "inventory", "suite", "mixed-load"]
        result = subprocess.run(command, cwd=ROOT, env=env, capture_output=True, encoding="utf-8", timeout=15)
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        rows = [line.split()[0] for line in result.stdout.splitlines() if line.startswith("MX-FPS-")]
        self.assertEqual(rows, [case for case, _, _ in MIXED_CASES])

    def test_exact_case_dispatches_the_registered_group_and_platform_once(self):
        results = Path("results with spaces")
        for action in ("measure", "check"):
            for case in MIXED_CASES:
                with self.subTest(action=action, case=case[0]), patch.object(runner, "run", return_value=23) as run:
                    command = selected_command(["bench", "fps", action, "case", case[0]], results)
                    self.assertEqual(command[:2], ["--_fps", action])
                    self.assertEqual(verify.main(command), 23)
                    run.assert_called_once()
                    self.assertEqual(cases_in(run.call_args), (case,))
                    self.assertEqual(run.call_args.args[1], results)
                    self.assertEqual(run.call_args.kwargs, {"check": action == "check"})

    def test_suite_and_platform_filter_dispatch_matches_published_case_order(self):
        rows = (
            (["bench", "fps", "inventory", "suite", "mixed-load"], "inventory", MIXED_CASES),
            (["bench", "fps", "measure", "suite", "mixed-load", "group", "engine", "--platform", "browser"],
             "run", (MIXED_CASES[2],)),
            (["bench", "fps", "check", "suite", "mixed-load", "group", "game"],
             "run", (MIXED_CASES[1], MIXED_CASES[3])),
            (["bench", "fps", "check", "suite", "floppy", "group", "game", "--platform", "native"],
             "run", (("FL-FPS-02", "native", "game"), ("FL-FPS-06", "native", "game"))),
        )
        for words, entry, expected in rows:
            with self.subTest(words=words), patch.object(runner, entry, return_value=0) as call:
                self.assertEqual(verify.main(selected_command(words)), 0)
                call.assert_called_once()
                self.assertEqual(cases_in(call.call_args), expected)

    def test_existing_mixed_load_command_uses_the_same_checkpoint_runner(self):
        expected = selected_command(["bench", "fps", "check", "case", "MX-FPS-03"])
        for words in (["test", "fps", "MX-FPS-03", "engine", "--platform", "browser"],
                      ["runner", "bench", "fps", "MX-FPS-03", "all"]):
            with self.subTest(words=words), patch.object(runner, "run", return_value=0) as run:
                self.assertEqual(verify.main(selected_command(words)), 0)
                run.assert_called_once()
                self.assertEqual(cases_in(run.call_args), (MIXED_CASES[2],))
                self.assertTrue(run.call_args.kwargs["check"])
        with patch.object(runner, "run", return_value=0) as run:
            self.assertEqual(verify.main(expected), 0)
            self.assertEqual(cases_in(run.call_args), (MIXED_CASES[2],))

    def test_existing_suite_defaults_and_floppy_aliases_keep_the_same_selection(self):
        native_floppy = ("FL-FPS-01", "FL-FPS-02", "FL-FPS-05", "FL-FPS-06", "FL-FPS-09", "FL-FPS-11", "FL-FPS-13")
        browser_floppy_game = ("FL-FPS-04", "FL-FPS-08")
        for words, expected in (
            (["mixed_load_fps", "all"], tuple(case for case, _, _ in MIXED_CASES)),
            (["floppy_fps", "all"], native_floppy),
            (["floppy", "all"], native_floppy),
            (["floppy", "game", "--platform", "wasm"], browser_floppy_game),
            (["floppy_fps", "game", "--platform", "browser"], browser_floppy_game),
        ):
            with self.subTest(words=words), patch.object(runner, "run", return_value=0) as run:
                self.assertEqual(verify.main(selected_command(["test", "fps", *words])), 0)
                run.assert_called_once()
                self.assertEqual(tuple(item.id for item in run.call_args.args[0]), expected)

    def test_retired_aliases_and_selectors_are_rejected_before_dispatch(self):
        rows = [(["test", "fps", alias, "all"], f"Unknown FPS suite or case ID '{alias}'")
                for alias in ("mixed_scenes", "mixed-scene")]
        rows.extend([
            (["bench", "fps", "check", "case", "FL-FPS-15"], "Unknown FPS case or group"),
            (["bench", "fps", "measure", "case", "MX-FPS-01", "--platform", "browser"], "already selects"),
            (["test", "fps", "FL-FPS-08", "engine"], "belongs to the game group"),
        ])
        for words, reason in rows:
            with (self.subTest(words=words), patch.object(verify, "execute_command") as launch,
                  redirect_stdout(StringIO()) as console, redirect_stderr(StringIO()) as diagnostics):
                try:
                    code = verify.main([*words, "--plan"])
                except SystemExit as error:
                    code = error.code
                self.assertEqual(code, 2)
                self.assertIn(reason, console.getvalue() + diagnostics.getvalue())
                launch.assert_not_called()

    def test_compare_forwards_the_saved_run_path_without_selecting_cases(self):
        directory = Path("measurements with spaces")
        with patch.object(runner, "compare", return_value=1) as compare:
            self.assertEqual(verify.main(selected_command(["bench", "fps", "compare", str(directory)])), 1)
        compare.assert_called_once_with(str(directory))

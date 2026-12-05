"""Exercise FPS selection and combined reports with deterministic measurements."""

from contextlib import redirect_stdout
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from cli import parse_args
from commands import select_phases
from fps import execution, selection
from fps.floppy_fps import suite as floppy_fps
from fps.mixed_load_fps import suite as mixed_load_fps
from verify import main as verify_main


MIXED = (("FPS-01", "native"), ("FPS-02", "browser"), ("FPS-03", "native"), ("FPS-04", "browser"))
ENGINE = ("FD-FPS-01", "FD-FPS-02", "FD-FPS-03", "FD-FPS-04", "FD-FPS-05")
GAME = ("FD-FPS-06", "FD-FPS-07")
NATIVE_FLOPPY = tuple((case, "native") for case in ENGINE + GAME)
BROWSER_FLOPPY = tuple((case, "browser") for case in ENGINE + GAME)


def private_command(*selection, results=None):
    _, args = parse_args(["test", "fps", *selection])
    _, group = select_phases(args, results_dir=results)[0]
    _, command, _ = group[0]
    return command[2:]


def selected_pairs(target, group, platform):
    resolved = selection.resolve_selection(target, group, platform)
    return tuple((case.id, case.platform) for case in selection.select_cases(*resolved))


class FpsSelectionTests(unittest.TestCase):
    def test_suite_selection_pairs_each_group_with_the_requested_platform(self):
        for suite, group, platform, expected in (
            ("mixed_load_fps", "all", None, MIXED),
            ("mixed_load_fps", "engine", None, MIXED[:2]),
            ("mixed_load_fps", "game", None, MIXED[2:]),
            ("mixed_load_fps", "all", "native", MIXED[::2]),
            ("mixed_load_fps", "engine", "browser", (MIXED[1],)),
            ("mixed_load_fps", "game", "all", MIXED[2:]),
            ("floppy_fps", "all", None, NATIVE_FLOPPY),
            ("floppy_fps", "engine", None, NATIVE_FLOPPY[:5]),
            ("floppy_fps", "all", "browser", BROWSER_FLOPPY),
            ("floppy_fps", "game", "browser", BROWSER_FLOPPY[-2:]),
            ("floppy_fps", "engine", "all", (*NATIVE_FLOPPY[:5], *BROWSER_FLOPPY[:5])),
            ("all", "all", None, (*MIXED, *NATIVE_FLOPPY, *BROWSER_FLOPPY)),
            ("all", "engine", "native", (MIXED[0], *NATIVE_FLOPPY[:5])),
            ("all", "game", "browser", (MIXED[3], *BROWSER_FLOPPY[-2:])),
            ("all", "game", "all", (*MIXED[2:], *NATIVE_FLOPPY[-2:], *BROWSER_FLOPPY[-2:])),
        ):
            with self.subTest(suite=suite, group=group, platform=platform):
                self.assertEqual(selected_pairs(suite, group, platform), expected)

    def test_case_id_selects_each_defined_platform_by_default(self):
        for case, platform in MIXED:
            with self.subTest(case=case):
                self.assertEqual(selected_pairs(case, "all", None), ((case, platform),))
                self.assertEqual(selected_pairs(case, "all", platform), ((case, platform),))
        for case in ENGINE + GAME:
            group = "engine" if case in ENGINE else "game"
            with self.subTest(case=case):
                self.assertEqual(selected_pairs(case, group, None), ((case, "native"), (case, "browser")))
                self.assertEqual(selected_pairs(case, "all", "all"), ((case, "native"), (case, "browser")))
                self.assertEqual(selected_pairs(case, group, "browser"), ((case, "browser"),))
                self.assertEqual(selected_pairs(case, group, "native"), ((case, "native"),))

    def test_command_routes_new_selectors_and_rejects_empty_or_unknown_matches(self):
        self.assertEqual(private_command("all", "all"), ["--_fps", "all", "-", "both"])
        self.assertEqual(private_command("floppy_fps", "game", "--platform", "browser"),
                         ["--_fps", "floppy_fps", "game", "browser"])
        self.assertEqual(private_command("FPS-02", "engine"),
                         ["--_fps", "mixed_load_fps", "FPS-02", "both"])
        self.assertEqual(private_command("FD-FPS-07", "game"),
                         ["--_fps", "floppy_fps", "FD-FPS-07", "both"])
        for selection, message in (
            (("FPS-02", "engine", "--platform", "native"), "has no native cases"),
            (("FPS-03", "all", "--platform", "browser"), "has no browser cases"),
            (("FPS-01", "game"), "FPS-01 belongs to the engine group"),
            (("FD-FPS-07", "engine"), "FD-FPS-07 belongs to the game group"),
            (("FD-FPS-08", "all"), "Unknown FPS suite or case ID 'FD-FPS-08'"),
            (("engine", "all"), "Unknown FPS suite or case ID 'engine'"),
        ):
            with self.subTest(selection=selection), self.assertRaisesRegex(ValueError, message):
                private_command(*selection)

    def test_legacy_cli_names_route_to_the_same_workers_as_the_canonical_names(self):
        for legacy, canonical, worker in (
            (("mixed_scenes", "all"), ("mixed_load_fps", "all"), ["--_mixed-load-fps", "all"]),
            (("floppy", "all"), ("floppy_fps", "all"), ["--_floppy-fps", "all"]),
            (("mixed-scene", "all", "--platform=both"), ("mixed_load_fps", "all", "--platform=all"),
             ["--_fps", "mixed_load_fps", "-", "both"]),
            (("floppy", "game", "--platform", "wasm"), ("floppy_fps", "game", "--platform", "browser"),
             ["--_fps", "floppy_fps", "game", "browser"]),
        ):
            with self.subTest(legacy=legacy):
                self.assertEqual(private_command(*legacy), worker)
                self.assertEqual(private_command(*canonical), worker)

    def test_mixed_load_case_report_uses_the_canonical_suite_key(self):
        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO()):
            root = Path(temporary)
            with (patch.object(execution, "TEMP_ROOT", root / "temporary"),
                  patch.object(execution, "source_identity", return_value={"revision": "fixture"}),
                  patch.object(mixed_load_fps, "measure_cases", return_value=({"FPS-02": {"verdict": "passed"}}, {}))
                  as mixed_measure,
                  patch.object(floppy_fps, "measure_cases") as floppy_measure):
                self.assertEqual(verify_main(private_command("FPS-02", "engine", results=root)), 0)
            mixed_measure.assert_called_once()
            cases, directory, *_ = mixed_measure.call_args.args
            self.assertEqual(cases, ["FPS-02"])
            self.assertEqual(directory.name, "mixed-load-fps")
            floppy_measure.assert_not_called()
            report = json.loads((root / "fps/mixed_load_fps-FPS-02-both.json").read_text(encoding="utf-8"))
            self.assertEqual((report["suite"], report["selector"], report["platform"]),
                             ("mixed_load_fps", "FPS-02", "both"))
            self.assertEqual(report["cases"], {"FPS-02": {"browser": {"verdict": "passed"}}})
            self.assertTrue(report["passed"])

    def test_all_requires_every_platform_result_and_keeps_each_under_its_case_id(self):
        def mixed(cases, _directory, _source, artifacts):
            self.assertEqual(tuple(cases), tuple(case for case, _ in MIXED))
            self.assertIsInstance(artifacts, execution.Artifacts)
            return {case: {"verdict": "passed"} for case in cases}, {}

        def measure_floppy(cases, _directory, _source, *, platform, artifacts):
            self.assertEqual(tuple(cases), ENGINE + GAME)
            self.assertIsInstance(artifacts, execution.Artifacts)
            return {case: {"verdict": "unverified" if case == GAME[-1] and platform == "browser" else "passed"}
                    for case in cases if (case, platform) != (ENGINE[0], "browser")}

        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO()):
            root = Path(temporary)
            with (patch.object(execution, "TEMP_ROOT", root / "temporary"),
                  patch.object(execution, "source_identity", return_value={"revision": "fixture"}),
                  patch.object(mixed_load_fps, "measure_cases", side_effect=mixed) as mixed_measure,
                  patch.object(floppy_fps, "measure_cases", side_effect=measure_floppy) as floppy_measure):
                self.assertEqual(verify_main(private_command("all", "all", results=root)), 1)
            report = json.loads((root / "fps/all-both.json").read_text(encoding="utf-8"))
            self.assertFalse(report["passed"])
            self.assertEqual((report["schema"], report["suite"], report["platform"]), (1, "all", "both"))
            self.assertGreaterEqual(report["elapsed_seconds"], 0)
            rows = report["cases"]
            self.assertEqual(sum(len(rows[case]) for case in rows), 18)
            self.assertEqual({(case, platform) for case, platforms in rows.items() for platform in platforms},
                             set((*MIXED, *NATIVE_FLOPPY, *BROWSER_FLOPPY)))
            self.assertEqual(rows[GAME[-1]]["native"]["verdict"], "passed")
            self.assertEqual(rows[GAME[-1]]["browser"]["verdict"], "unverified")
            self.assertEqual(rows[ENGINE[0]]["browser"]["verdict"], "failed")
            self.assertEqual(rows[ENGINE[0]]["browser"]["reason"], "No result for the selected case.")
            self.assertTrue(all(call.kwargs["artifacts"] is mixed_measure.call_args.args[-1]
                                for call in floppy_measure.call_args_list))

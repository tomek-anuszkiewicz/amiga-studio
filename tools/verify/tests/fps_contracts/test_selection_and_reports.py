"""Exercise FPS selection and combined reports with deterministic measurements."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from itertools import product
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

from .fixtures import FPS_CASES


def private_command(*selection, results=None):
    _, args = parse_args(["test", "fps", *selection])
    _, group = select_phases(args, results_dir=results)[0]
    _, command, _ = group[0]
    return command[2:]


def selected_pairs(target, group, platform):
    resolved = selection.resolve_selection(target, group, platform)
    return tuple((case.id, case.platform) for case in selection.select_cases(*resolved))


def expected_pairs(suite, group, platform):
    return tuple((case, target) for owner, case, target, role, _ in FPS_CASES
                 if suite in ("all", owner) and group in ("all", role) and platform in ("all", target))


class FpsSelectionTests(unittest.TestCase):
    def assert_preview(self, args, pairs):
        console = StringIO()
        with redirect_stdout(console):
            self.assertEqual(verify_main(["test", "fps", *args, "--plan"]), 0)
        labels = ", ".join(f"{case}/{platform}" for case, platform in pairs)
        self.assertIn(f"({labels})", console.getvalue())

    def test_preview_and_suite_filters_keep_catalogue_order_and_defaults(self):
        for suite, group, platform in product(
            ("mixed_load_fps", "floppy_fps", "all"), ("engine", "game", "all"),
            (None, "native", "browser", "all"),
        ):
            with self.subTest(suite=suite, group=group, platform=platform):
                default = "native" if suite == "floppy_fps" else "all"
                expected = expected_pairs(suite, group, platform or default)
                self.assertEqual(selected_pairs(suite, group, platform), expected)
                flags = ["--platform", platform] if platform else []
                self.assert_preview([suite, group, *flags], expected)
        self.assertEqual(len({case for case, _ in selected_pairs("all", "all", None)}), 18)

    def test_each_id_selects_exactly_one_case_with_either_accepted_group(self):
        for _, case, platform, group, _ in FPS_CASES:
            for requested_group, requested_platform in product((group, "all"), (None, platform, "all")):
                with self.subTest(case=case, group=requested_group, platform=requested_platform):
                    flags = ["--platform", requested_platform] if requested_platform else []
                    self.assert_preview([case, requested_group, *flags], ((case, platform),))
            with self.subTest(case=case):
                other_group = "game" if group == "engine" else "engine"
                other_platform = "browser" if platform == "native" else "native"
                with self.assertRaisesRegex(ValueError, f"{case} belongs to the {group} group"):
                    private_command(case, other_group)
                with self.assertRaisesRegex(ValueError, f"has no {other_platform} cases"):
                    private_command(case, group, "--platform", other_platform)

    def test_command_routes_and_rejects_missing_group_or_retired_ids(self):
        self.assertEqual(private_command("all", "all"), ["--_fps", "all", "-", "both"])
        self.assertEqual(private_command("mixed_load_fps", "all"), ["--_mixed-load-fps", "all"])
        for platform in ("all", "both"):
            with self.subTest(platform=platform):
                self.assertEqual(private_command("mixed_load_fps", "all", f"--platform={platform}"),
                                 ["--_fps", "mixed_load_fps", "-", "both"])
        self.assertEqual(private_command("floppy_fps", "game", "--platform", "browser"),
                         ["--_fps", "floppy_fps", "game", "browser"])
        self.assertEqual(private_command("MX-FPS-03", "engine"),
                         ["--_fps", "mixed_load_fps", "MX-FPS-03", "both"])
        self.assertEqual(private_command("FL-FPS-08", "game"),
                         ["--_fps", "floppy_fps", "FL-FPS-08", "both"])
        for case in ("FPS-01", "FPS-02", "FPS-03", "FPS-04", "FD-FPS-01", "FD-FPS-02",
                     "FD-FPS-03", "FD-FPS-04", "FD-FPS-05", "FD-FPS-06", "FD-FPS-07", "FL-FPS-15", "engine"):
            with self.subTest(case=case), self.assertRaisesRegex(ValueError, f"Unknown FPS suite or case ID '{case}'"):
                private_command(case, "all")
        with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
            private_command("FL-FPS-01")

    def test_floppy_alias_routes_to_the_same_workers_as_the_canonical_name(self):
        for alias, canonical, worker in (
            (("floppy", "all"), ("floppy_fps", "all"), ["--_floppy-fps", "all"]),
            (("floppy", "game", "--platform", "wasm"), ("floppy_fps", "game", "--platform", "browser"),
             ["--_fps", "floppy_fps", "game", "browser"]),
        ):
            with self.subTest(alias=alias):
                self.assertEqual(private_command(*alias), worker)
                self.assertEqual(private_command(*canonical), worker)

    def test_retired_mixed_load_names_are_rejected_before_dispatch(self):
        for alias, options in (("mixed_scenes", []), ("mixed-scene", ["--platform=both"])):
            with (self.subTest(alias=alias), redirect_stderr(StringIO()) as output,
                  patch("verify.execute_command") as launch, self.assertRaises(SystemExit) as error):
                verify_main(["test", "fps", alias, "all", *options])
            launch.assert_not_called()
            self.assertEqual(error.exception.code, 2)
            self.assertIn(f"Unknown FPS suite or case ID '{alias}'", output.getvalue())
            self.assertIn("mixed_load_fps", output.getvalue())

    def test_mixed_load_case_report_uses_the_canonical_suite_key(self):
        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO()):
            root = Path(temporary)
            with (patch.object(execution, "TEMP_ROOT", root / "temporary"),
                  patch.object(execution, "source_identity", return_value={"revision": "fixture"}),
                  patch.object(mixed_load_fps, "measure_cases", return_value=({"MX-FPS-03": {"verdict": "passed"}}, {}))
                  as mixed_measure,
                  patch.object(floppy_fps, "measure_cases") as floppy_measure):
                self.assertEqual(verify_main(private_command("MX-FPS-03", "engine", results=root)), 0)
            mixed_measure.assert_called_once()
            cases, directory, *_ = mixed_measure.call_args.args
            self.assertEqual(cases, ["MX-FPS-03"])
            self.assertEqual(directory.name, "mixed-load-fps")
            floppy_measure.assert_not_called()
            report = json.loads((root / "fps/mixed_load_fps-MX-FPS-03-both.json").read_text(encoding="utf-8"))
            self.assertEqual((report["suite"], report["selector"], report["platform"]),
                             ("mixed_load_fps", "MX-FPS-03", "both"))
            self.assertEqual(report["cases"], {"MX-FPS-03": {"browser": {"verdict": "passed"}}})
            self.assertTrue(report["passed"])

    def test_combined_report_keeps_platform_rows_in_catalogue_order_and_requires_every_result(self):
        pairs = expected_pairs("all", "all", "all")
        rates = {case: 100 + index for index, (case, _) in enumerate(pairs)}
        for rejected, omitted in ((None, None), ("FL-FPS-08", None), (None, "FL-FPS-03")):
            def mixed(cases, _directory, _source, artifacts):
                self.assertEqual(tuple(cases), tuple(case for case, _ in expected_pairs("mixed_load_fps", "all", "all")))
                self.assertIsInstance(artifacts, execution.Artifacts)
                return {case: {"verdict": "passed", "fps": rates[case]} for case in cases}, {}

            def measure_floppy(cases, _directory, _source, *, platform, artifacts):
                self.assertEqual(tuple(cases), tuple(case for case, _ in expected_pairs("floppy_fps", "all", platform)))
                self.assertIsInstance(artifacts, execution.Artifacts)
                return {case: {"verdict": "unverified" if case == rejected else "passed", "fps": rates[case]}
                        for case in cases if case != omitted}

            with (self.subTest(unverified=rejected, missing=omitted),
                  tempfile.TemporaryDirectory() as temporary, redirect_stdout(StringIO())):
                root = Path(temporary)
                with (patch.object(execution, "TEMP_ROOT", root / "temporary"),
                      patch.object(execution, "source_identity", return_value={"revision": "fixture"}),
                      patch.object(mixed_load_fps, "measure_cases", side_effect=mixed) as mixed_measure,
                      patch.object(floppy_fps, "measure_cases", side_effect=measure_floppy) as floppy_measure):
                    self.assertEqual(verify_main(private_command("all", "all", results=root)), int(bool(rejected or omitted)))
                report = json.loads((root / "fps/all-both.json").read_text(encoding="utf-8"))
                self.assertEqual(report["passed"], not (rejected or omitted))
                self.assertEqual((report["schema"], report["suite"], report["platform"]), (1, "all", "both"))
                self.assertGreaterEqual(report["elapsed_seconds"], 0)
                rows = report["cases"]
                self.assertEqual(tuple((case, platform) for case, platforms in rows.items() for platform in platforms),
                                 pairs)
                for case, platform in pairs:
                    row = rows[case][platform]
                    if case == omitted:
                        self.assertEqual(row, {"verdict": "failed", "reason": "No result for the selected case."})
                    else:
                        self.assertEqual(row, {"verdict": "unverified" if case == rejected else "passed",
                                               "fps": rates[case]})
                self.assertTrue(all(call.kwargs["artifacts"] is mixed_measure.call_args.args[-1]
                                    for call in floppy_measure.call_args_list))

    def test_cross_platform_floppy_summary_follows_catalogue_order_after_measurement(self):
        source = {"revision": "fixture"}
        console = StringIO()
        with (tempfile.TemporaryDirectory() as temporary, redirect_stdout(console),
              patch.object(execution, "source_identity", return_value=source),
              patch.object(floppy_fps, "source_identity", return_value=source),
              patch.object(floppy_fps, "reference_data", return_value={}),
              patch.object(floppy_fps, "build_settings", return_value={}),
              patch.object(floppy_fps, "wasm_build_settings", return_value={}),
              patch.object(floppy_fps, "optional_path", return_value=None),
              patch.object(floppy_fps, "read_kickstart", return_value=b"rom"),
              patch.object(floppy_fps, "build_game", return_value=Path("fixture")),
              patch.object(floppy_fps, "measure"), patch.object(floppy_fps, "measure_browser"),
              patch.object(floppy_fps, "compare", side_effect=lambda row, _: row.update(verdict="passed"))):
            root = Path(temporary)
            with patch.object(execution, "TEMP_ROOT", root / "temporary"):
                self.assertEqual(
                    verify_main(private_command("floppy_fps", "game", "--platform", "all", results=root)), 0,
                )
        lines = console.getvalue().splitlines()
        self.assertEqual(
            [line.split()[2] for line in lines if line.startswith("[INFO] Measuring FL-FPS-")],
            ["FL-FPS-02", "FL-FPS-06", "FL-FPS-04", "FL-FPS-08"],
        )
        self.assertEqual(
            [line.split()[1] for line in lines if line.startswith("[INFO] FL-FPS-")],
            ["FL-FPS-02", "FL-FPS-04", "FL-FPS-06", "FL-FPS-08"],
        )
        self.assertLess(
            max(index for index, line in enumerate(lines) if line.startswith("[INFO] Measuring FL-FPS-")),
            min(index for index, line in enumerate(lines) if line.startswith("[INFO] FL-FPS-")),
        )

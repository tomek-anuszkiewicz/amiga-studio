"""Verify native component case selection and build settings."""

import os
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import component_performance as components
from component_performance_peak import CASES, PROTOCOL, REFERENCE, Reference
from component_performance_peak_compare import validate_reference


class ComponentInventoryTests(unittest.TestCase):
    def test_inventory_lists_all_approved_cases_with_platform_and_workload(self):
        rows = components.inventory()
        self.assertEqual(len(rows), 53)
        self.assertEqual([row["case_id"] for row in rows], list(CASES))
        self.assertTrue(all(row["platform"] == "native" and row["description"].strip() for row in rows))
        reference = Reference.load()
        self.assertIsNone(reference.error)
        self.assertEqual(set(reference.document["cases"]), set(CASES))
        validate_reference(reference.document, CASES, CASES, PROTOCOL)
        self.assertEqual(REFERENCE.name, "component_performance_reference.json")
        timers = next(row for row in components.inventory("machine_loop") if row["case_id"] == "CIA-01-cascade")
        self.assertIn("Timer A", timers["description"])
        self.assertIn("Timer B", timers["description"])
        self.assertEqual(timers["group"], "machine_loop")
        self.assertEqual([row["case_id"] for row in components.inventory("cpu")], ["cpu/rle_roundtrip"])
        with self.assertRaisesRegex(ValueError, "Unknown component benchmark group"):
            components.inventory("unknown")

    def test_bench_build_selects_the_named_artifact_and_profile(self):
        stdout = '\n'.join([
            '{"reason":"compiler-artifact","target":{"name":"earlier","kind":["bench"]},'
            '"executable":"earlier","profile":{}}',
            '{"reason":"compiler-artifact","target":{"name":"bench_instructions","kind":["bench"]},'
            '"executable":"roundtrip","features":[],"profile":{"opt_level":"3"}}',
            '{"reason":"build-finished","success":true}',
        ])
        result = subprocess.CompletedProcess([], 0, stdout, "")
        identity = {"pgo": {"mode": "off", "profile_sha256": None}}
        pgo = Mock(target="fixture-target", settings={"artifact": {"cargo_profile": "bench",
            "name": "bench_instructions", "kind": "bench", "features": [],
        }}, environment={"CARGO_INCREMENTAL": "0", "CARGO_ENCODED_RUSTFLAGS": "-C\x1ffixture-stack",
                         "CARGO_PROFILE_BENCH_LTO": "off"})
        pgo.artifact_identity.return_value = identity
        with (patch.dict(os.environ, {"CARGO_INCREMENTAL": "1"}, clear=True),
              patch.object(components, "prepare_native_build", return_value=pgo) as select,
              patch.object(components, "command", return_value=result) as command):
            binary, profile, recorded = components.build_target("cpu_tests", "bench_instructions")
        select.assert_called_once_with(components.REPO_ROOT, package="cpu_tests", kind="bench",
                                       name="bench_instructions", cargo_profile="bench",
                                       environment={"CARGO_INCREMENTAL": "0"})
        command.assert_called_once_with([
            "cargo", "bench", "--locked", "--no-run", "-p", "cpu_tests", "--bench", "bench_instructions",
            "--message-format=json", "--target", "fixture-target",
        ], env=pgo.environment)
        selected = components.REPO_ROOT / "roundtrip"
        pgo.artifact_identity.assert_called_once_with(selected, {"opt_level": "3"})
        self.assertEqual((binary, profile, recorded), (selected, {"opt_level": "3"}, identity))

    def test_artifact_directory_does_not_change_build_compatibility(self):
        with patch.dict(os.environ, {"CARGO_TARGET_DIR": "new-output"}, clear=True):
            self.assertFalse(components.build_overrides_present())
        with patch.dict(os.environ, {"CARGO_BUILD_RUSTFLAGS": "-C opt-level=2"}, clear=True):
            self.assertTrue(components.build_overrides_present())

    def test_only_enabled_incremental_compilation_is_a_local_override(self):
        for name, value, enabled in (
            ("CARGO_INCREMENTAL", "1", True),
            ("CARGO_BUILD_INCREMENTAL", "1", True),
            ("CARGO_BUILD_INCREMENTAL", "true", True),
            ("CARGO_INCREMENTAL", "0", False),
            ("CARGO_BUILD_INCREMENTAL", "false", False),
        ):
            with self.subTest(name=name, value=value), patch.dict(os.environ, {name: value}, clear=True):
                self.assertIs(components.build_overrides_present(), enabled)


if __name__ == "__main__":
    unittest.main()

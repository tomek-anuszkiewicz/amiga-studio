"""Check the native floppy engine build and sample command."""

import json
import os
from pathlib import Path
import subprocess
import unittest
from unittest.mock import Mock, patch

from fps import execution
from fps.floppy_fps.native import engine


class FloppyNativeEngineTests(unittest.TestCase):
    def test_native_engine_build_selects_the_floppy_example_and_returns_its_executable(self):
        executable = Path("build") / "examples" / "floppy_fps"
        artifacts = [
            {"reason": "compiler-artifact", "target": {"name": "mixed_load_fps", "kind": ["example"]},
             "executable": str(executable.with_name("mixed_load_fps"))},
            {"reason": "compiler-artifact", "target": {"name": "floppy_fps", "kind": ["example"]}, "features": [],
             "executable": str(executable), "profile": {"opt_level": "3"}},
            {"reason": "compiler-artifact", "target": {"name": "floppy_fps", "kind": ["bin"]},
             "executable": str(Path("build") / "floppy_fps")},
        ]
        stdout = "\n".join(json.dumps(artifact) for artifact in artifacts).encode("utf-8")
        build = subprocess.CompletedProcess([], 0, stdout, b"")
        identity = {"pgo": {"mode": "off", "profile_sha256": None}}
        pgo = Mock(target="fixture-target", settings={"artifact": {"cargo_profile": "release",
            "name": "floppy_fps", "kind": "example", "features": [],
        }}, environment={"CARGO_INCREMENTAL": "0", "CARGO_ENCODED_RUSTFLAGS": "-C\x1ffixture-stack",
                         "CARGO_PROFILE_RELEASE_LTO": "off"})
        pgo.artifact_identity.return_value = identity
        with (patch.dict(os.environ, {"CARGO_INCREMENTAL": "1"}, clear=True),
              patch.object(execution, "prepare_native_build", return_value=pgo) as select,
              patch.object(execution.subprocess, "run", return_value=build) as run):
            result = engine.build_example()

        select.assert_called_once_with(execution.REPO_ROOT, package="machine_loop", kind="example",
                                       name="floppy_fps", cargo_profile="release", features=(),
                                       environment={"CARGO_INCREMENTAL": "0"})
        run.assert_called_once_with(
            ["cargo", "build", "--locked", "--release", "-p", "machine_loop",
             "--example", "floppy_fps", "--message-format=json", "--target", "fixture-target"],
            cwd=execution.REPO_ROOT, env=pgo.environment, timeout=execution.BUILD_TIMEOUT, capture_output=True,
        )
        selected = (execution.REPO_ROOT / executable).resolve()
        pgo.artifact_identity.assert_called_once_with(selected, {"opt_level": "3"})
        self.assertEqual(result, (selected, identity))

    def test_native_engine_passes_the_workload_and_decodes_the_sample(self):
        executable = Path("build") / "examples" / "floppy_fps"
        observations = {"error": None, "field_boundaries_ns": [[40, 0], [41, 24_000_000_000]]}
        with patch.object(engine, "command", return_value=json.dumps(observations)) as command:
            result = engine.measure(executable, "ejected_spinning")

        command.assert_called_once_with([str(executable), "ejected_spinning", "--peak"],
                                        env=None, timeout=execution.SAMPLE_TIMEOUT, windows_process_tree=True)
        self.assertEqual(result, observations)

"""Exercise failure reporting for the native Mixed Load FPS diagnostic."""

from contextlib import redirect_stderr
from io import StringIO
import os
import subprocess
import unittest
from unittest.mock import Mock, patch

from fps.mixed_load_fps.native import engine


class FpsBuildTests(unittest.TestCase):
    def test_failed_native_mixed_load_fps_build_omits_raw_archive_under_local_overrides(self):
        archive, output = Mock(), StringIO()
        build = subprocess.CompletedProcess([], 23, "", "fixture local build diagnostic")
        with (
            patch.dict(os.environ, {"RUSTFLAGS": "fixture-local-flags"}, clear=True),
            patch.object(engine, "prepare_native_build",
                         return_value=Mock(target="fixture-target", environment={})) as prepare,
            patch.object(engine.subprocess, "run", return_value=build),
            redirect_stderr(output),
        ):
            self.assertEqual(engine.run([], archive), 23)

        self.assertEqual(prepare.call_args.kwargs["environment"],
                         {"RUSTFLAGS": "fixture-local-flags", "CARGO_INCREMENTAL": "0"})
        self.assertEqual(output.getvalue(), "FPS build exited 23 with local release overrides.\n")
        archive.attachment.assert_not_called()

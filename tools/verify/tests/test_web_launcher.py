"""The browser launcher passes the build contract to a real child process."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from textwrap import dedent
import unittest
import venv


LAUNCHER = Path(__file__).resolve().parents[3] / "tools/web.py"
USAGE = "Usage: python tools/web.py <build|serve>"
EXPECTED_SETTINGS = {
    "RUSTUP_TOOLCHAIN": "nightly",
    "CARGO_UNSTABLE_BUILD_STD": "std,panic_abort",
    "CARGO_BUILD_WARNINGS": "deny",
    "NO_COLOR": "true",
    "RUSTFLAGS": (
        "-C target-feature=+atomics,+bulk-memory,+mutable-globals -C link-arg=--shared-memory "
        "-C link-arg=--max-memory=4294967296 -C link-arg=--import-memory "
        "-C link-arg=--export=__wasm_init_tls -C link-arg=--export=__tls_size "
        "-C link-arg=--export=__tls_align -C link-arg=--export=__tls_base"
    ),
}
CALLER_SETTINGS = {
    "RUSTUP_TOOLCHAIN": "stable",
    "CARGO_UNSTABLE_BUILD_STD": "std",
    "CARGO_BUILD_WARNINGS": "allow",
    "NO_COLOR": "false",
    "RUSTFLAGS": "-C debuginfo=1",
}
RECORD_TRUNK = dedent("""\
    import json
    import os
    from pathlib import Path
    import sys

    names = os.environ["WEB_TEST_KEYS"].split()
    Path(os.environ["WEB_TEST_RECORD"]).write_text(json.dumps({
        "directory": str(Path.cwd().resolve()),
        "arguments": sys.orig_argv[1:],
        "environment": {name: os.environ.get(name) for name in names},
    }), encoding="utf-8")
    print("Trunk stdout")
    print("Trunk stderr", file=sys.stderr)
    sys.exit(int(os.environ["WEB_TEST_EXIT"]))
""")
RECORD_CALLER = dedent("""\
    import json
    import os
    from pathlib import Path
    import runpy
    import sys

    launcher, record, *arguments = sys.argv[1:]
    sys.argv = [launcher, *arguments]

    directory = Path.cwd().resolve()
    environment = dict(os.environ)
    names = environment["WEB_TEST_KEYS"].split()
    try:
        runpy.run_path(launcher, run_name="__main__")
    finally:
        Path(record).write_text(json.dumps({
            "directory": str(directory),
            "directory_unchanged": Path.cwd().resolve() == directory,
            "environment_unchanged": os.environ == environment,
            "environment": {name: environment[name] for name in names if name in environment},
        }), encoding="utf-8")
""")


class WebLauncherContracts(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory(prefix="web launcher "))
        root = Path(directory).resolve()
        self.repo = root / "checkout"
        self.caller = root / "caller"
        self.bin_dir = root / "bin"
        self.launcher = self.repo / "tools/web.py"
        self.trunk_record = root / "trunk.json"
        self.caller_record = root / "caller.json"
        for path in (self.launcher.parent, self.caller, self.bin_dir):
            path.mkdir(parents=True)
        shutil.copyfile(LAUNCHER, self.launcher)

    def install_recording_trunk(self):
        # Python executes the script named by the first argument (build or serve).
        if os.name == "nt":
            venv.EnvBuilder(with_pip=False).create(self.bin_dir)
            self.bin_dir /= "Scripts"
            shutil.copyfile(self.bin_dir / "python.exe", self.bin_dir / "trunk.exe")
        else:
            (self.bin_dir / "trunk").symlink_to(Path(sys.executable).resolve())
        for action in ("build", "serve"):
            (self.repo / action).write_text(RECORD_TRUNK, encoding="utf-8")

    def invoke(self, arguments, *, settings=None, status=0, record_caller=False):
        passthrough = {"WEB_TEST_SENTINEL": "caller value", "TRUNK_BUILD_DIST": "case distribution"}
        env = {name: value for name, value in os.environ.items() if name not in EXPECTED_SETTINGS}
        env.update(
            PATH=str(self.bin_dir),
            WEB_TEST_KEYS=" ".join([*EXPECTED_SETTINGS, *passthrough]),
            WEB_TEST_RECORD=str(self.trunk_record),
            WEB_TEST_EXIT=str(status),
            **passthrough,
        )
        if settings is not None:
            env.update(settings)
        self.trunk_record.unlink(missing_ok=True)
        command = [sys.executable, str(self.launcher), *arguments]
        if record_caller:
            command = [sys.executable, "-c", RECORD_CALLER, str(self.launcher),
                       str(self.caller_record), *arguments]
        return subprocess.run(command, cwd=self.caller, env=env,
                              capture_output=True, text=True, encoding="utf-8", timeout=15)

    def test_build_and_serve_forward_settings_streams_and_exit_status(self):
        self.install_recording_trunk()
        for action in ("build", "serve"):
            for settings, status in ((CALLER_SETTINGS, 0), (None, 23)):
                with self.subTest(action=action, status=status):
                    result = self.invoke([action], settings=settings, status=status, record_caller=True)
                    self.assertEqual(result.returncode, status, result.stderr)
                    self.assertEqual(result.stdout, "Trunk stdout\n")
                    self.assertEqual(result.stderr, "Trunk stderr\n")
                    child = json.loads(self.trunk_record.read_text(encoding="utf-8"))
                    self.assertEqual(child, {
                        "directory": str(self.repo),
                        "arguments": [action, "--release", "--locked", "--no-sri"],
                        "environment": {**EXPECTED_SETTINGS, "WEB_TEST_SENTINEL": "caller value",
                                        "TRUNK_BUILD_DIST": "case distribution"},
                    })
                    caller = json.loads(self.caller_record.read_text(encoding="utf-8"))
                    self.assertEqual(caller["directory"], str(self.caller))
                    self.assertTrue(caller["directory_unchanged"])
                    self.assertTrue(caller["environment_unchanged"])
                    original = caller["environment"]
                    self.assertEqual({name: original[name] for name in EXPECTED_SETTINGS if name in original},
                                     settings or {})

    def test_usage_and_invalid_inputs_do_not_start_trunk(self):
        self.install_recording_trunk()
        for arguments, status, diagnostic in (
            ([], 0, ""),
            (["invalid"], 1, "Unknown action: invalid"),
            (["build", "serve"], 1, "Expected exactly one action."),
        ):
            with self.subTest(arguments=arguments):
                result = self.invoke(arguments)
                self.assertEqual(result.returncode, status, result.stderr)
                self.assertIn(USAGE, result.stdout)
                self.assertEqual(result.stderr.strip(), diagnostic)
                self.assertFalse(self.trunk_record.exists())

    def test_missing_trunk_fails_with_a_diagnostic(self):
        result = self.invoke(["build"], settings=CALLER_SETTINGS, record_caller=True)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("Could not start Trunk:", result.stderr)
        self.assertFalse(self.trunk_record.exists())
        caller = json.loads(self.caller_record.read_text(encoding="utf-8"))
        self.assertTrue(caller["directory_unchanged"])
        self.assertTrue(caller["environment_unchanged"])


if __name__ == "__main__":
    unittest.main()

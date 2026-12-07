"""Application commands build the intended target before launching it."""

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

ROOT = Path(__file__).resolve().parents[2]
RECORD_BUILD = dedent("""\
    import json
    import os
    from pathlib import Path
    import sys
    action, *options = sys.orig_argv[1:]
    record = {
        "action": action, "options": options, "directory": str(Path.cwd().resolve()),
        "target_dir": os.environ["CARGO_TARGET_DIR"],
        "environment": os.environ["APP_TEST_SENTINEL"],
    }
    with open(os.environ["APP_TEST_BUILD_RECORD"], "a", encoding="utf-8") as stream:
        print(json.dumps(record), file=stream)
    if status := int(os.environ["APP_TEST_BUILD_STATUS"]):
        sys.exit(status)
    for name, kind, path in (
        ("amiga-studio", "example", "wrong-example"),
        ("gui-inspector", "bin", "wrong-binary"),
        ("amiga-studio", "bin", os.environ["APP_TEST_EXECUTABLE"]),
    ):
        print(json.dumps({"reason": "compiler-artifact", "target": {"name": name, "kind": [kind]},
                          "executable": path}))
""")
RECORD_WEB = dedent("""\
    import json
    import os
    from pathlib import Path
    import sys

    from web_contract import REPO_ROOT, add_package_arguments


    if __name__ == "__main__":
        action, *options = sys.argv[1:]
        record = {"action": action, "options": options, "directory": str(Path.cwd().resolve())}
        with open(os.environ["APP_TEST_BUILD_RECORD"], "a", encoding="utf-8") as stream:
            print(json.dumps(record), file=stream)
        if status := int(os.environ["APP_TEST_BUILD_STATUS"]):
            print("Library asset is missing", file=sys.stderr)
            sys.exit(status)
        if action == "serve":
            port = options[options.index("--port") + 1]
            print(f"http://127.0.0.1:{port}/")
            sys.exit(int(os.environ["APP_TEST_LAUNCH_STATUS"]))
        output = Path(options[options.index("--output") + 1]) if options else REPO_ROOT / ".agent/tmp/web-dist"
        print(output)
""")
RECORD_LAUNCH = dedent("""\
    import json
    import os
    from pathlib import Path
    import sys

    Path(os.environ["APP_TEST_LAUNCH_RECORD"]).write_text(json.dumps({
        "executable": os.environ.get("APP_TEST_SHELL_EXECUTABLE", str(Path(sys.executable).resolve())),
        "directory": str(Path.cwd().resolve()),
        "arguments": sys.argv[1:],
        "environment": os.environ["APP_TEST_SENTINEL"],
    }), encoding="utf-8")
    sys.exit(int(os.environ["APP_TEST_LAUNCH_STATUS"]))
""")


class ApplicationCommands(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory(prefix="app commands "))).resolve()
        self.repo = root / "checkout"
        self.caller = root / "caller"
        self.bin_dir = root / "bin"
        self.target_dir = root / "caller target"
        self.app = self.repo / "tools/app.py"
        for path in (self.app.parent, self.caller, self.bin_dir, self.target_dir):
            path.mkdir(parents=True)
        shutil.copyfile(ROOT / "tools/app.py", self.app)
        shutil.copyfile(ROOT / "tools/web.py", self.app.with_name("web_contract.py"))
        self.app.with_name("web.py").write_text(RECORD_WEB, encoding="utf-8")
        if os.name == "nt":
            venv.EnvBuilder(with_pip=False).create(self.bin_dir)
            self.bin_dir /= "Scripts"
            for name in ("cargo.exe", "amiga-studio.exe"):
                shutil.copyfile(self.bin_dir / "python.exe", self.bin_dir / name)
            self.executable = self.bin_dir / "amiga-studio.exe"
        else:
            for name in ("cargo", "amiga-studio"):
                # The child launcher runs the fixture script named by its first argument.
                child = self.bin_dir / name
                child.write_text(
                    '#!/bin/sh\nexport APP_TEST_SHELL_EXECUTABLE="$0"\n'
                    f'exec "{sys.executable}" "$@"\n',
                    encoding="utf-8",
                )
                child.chmod(0o755)
            self.executable = self.bin_dir / "amiga-studio"
        (self.repo / "build").write_text(RECORD_BUILD, encoding="utf-8")
        self.build_record = root / "build.jsonl"
        self.launch_record = root / "launch.json"

    def invoke(self, *arguments, build_status=0, launch_status=0, **overrides):
        environment = {key: value for key, value in os.environ.items() if not key.startswith("TRUNK_")}
        environment.update(
            PATH=str(self.bin_dir), CARGO_TARGET_DIR=str(self.target_dir), RUST_LOG="warn",
            APP_TEST_SENTINEL="caller value", APP_TEST_BUILD_STATUS=str(build_status),
            APP_TEST_LAUNCH_STATUS=str(launch_status), APP_TEST_EXECUTABLE=str(self.executable),
            APP_TEST_BUILD_RECORD=str(self.build_record), APP_TEST_LAUNCH_RECORD=str(self.launch_record),
            **overrides,
        )
        self.build_record.unlink(missing_ok=True)
        self.launch_record.unlink(missing_ok=True)
        return subprocess.run(
            [sys.executable, str(self.app), *arguments], cwd=self.caller, env=environment,
            capture_output=True, encoding="utf-8", timeout=15,
        )

    def build_records(self):
        return [json.loads(line) for line in self.build_record.read_text(encoding="utf-8").splitlines()]

    def assert_native_build(self, profile):
        self.assertEqual(self.build_records(), [{
            "action": "build",
            "options": ["-p", "gui", "--bin", "amiga-studio", "--profile", profile,
                        "--message-format=json-render-diagnostics"],
            "directory": str(self.repo),
            "target_dir": str(self.target_dir),
            "environment": "caller value",
        }])

    def test_root_help_lists_all_commands_without_building_or_launching(self):
        outputs = []
        for arguments in ((), ("--help",)):
            with self.subTest(arguments=arguments):
                result = self.invoke(*arguments)
                outputs.append(result.stdout)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stderr, "")
                self.assertFalse(self.build_record.exists())
                self.assertFalse(self.launch_record.exists())
        default, explicit = outputs
        self.assertEqual(default, explicit)
        for command in ("native build", "native run", "browser build", "browser run"):
            self.assertIn(command, default)

    def test_native_build_uses_cargos_release_executable(self):
        result = self.invoke("native", "build")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), str(self.executable))
        self.assert_native_build("release")
        self.assertFalse(self.launch_record.exists())

    def test_native_run_uses_requested_profile_and_preserves_arguments_and_exit_status(self):
        result = self.invoke("native", "run", "--profile", "dev", "--", "-c", RECORD_LAUNCH,
                             "--dev", "argument with spaces", launch_status=29)
        self.assertEqual(result.returncode, 29, result.stderr)
        self.assert_native_build("dev")
        launch = json.loads(self.launch_record.read_text(encoding="utf-8"))
        self.assertEqual(launch["directory"], str(self.repo))
        self.assertEqual(launch["arguments"], ["--dev", "argument with spaces"])
        self.assertEqual(launch["environment"], "caller value")
        self.assertEqual(launch["executable"], str(self.executable))

    def test_native_build_failure_does_not_launch_existing_executable(self):
        result = self.invoke("native", "run", "--", "-c", RECORD_LAUNCH, build_status=37)
        self.assertEqual(result.returncode, 37, result.stderr)
        self.assert_native_build("release")
        self.assertTrue(self.executable.is_file())
        self.assertFalse(self.launch_record.exists())

    def test_browser_build_forwards_the_demo_and_external_game_selection(self):
        result = self.invoke("browser", "build", TRUNK_CONFIG="unrelated config")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), str(self.repo / ".agent/tmp/web-dist"))
        self.assertEqual(self.build_records(), [{"action": "build", "options": [],
                                                 "directory": str(self.repo)}])

        distribution = self.caller.parent / "custom output"
        game = self.caller.parent / "Library files/Chosen game"
        result = self.invoke("browser", "build", "../Library files/Chosen game",
                             "--output", "../custom output", "--docker")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), str(distribution))
        self.assertEqual(self.build_records(), [{
            "action": "build", "options": [str(game), "--output", str(distribution), "--docker"],
            "directory": str(self.repo),
        }])

    def test_browser_run_delegates_one_build_and_serve_request_with_exit_status(self):
        distribution = self.caller / "server distribution"
        result = self.invoke("browser", "run", "Library files/Chosen game", "--output",
                             distribution.name, "--port", "8189", launch_status=43)
        self.assertEqual(result.returncode, 43, result.stderr)
        self.assertEqual(result.stdout.strip(), "http://127.0.0.1:8189/")
        self.assertEqual(self.build_records(), [{
            "action": "serve", "options": [str(self.caller / "Library files/Chosen game"),
                                           "--output", str(distribution), "--port", "8189"],
            "directory": str(self.repo),
        }])

    def test_browser_build_failure_does_not_serve_stale_output(self):
        distribution = self.caller / "server distribution"
        distribution.mkdir()
        stale = distribution / "index.html"
        stale.write_text("stale browser Player", encoding="utf-8")
        result = self.invoke("browser", "run", "--output", distribution.name, build_status=47)
        self.assertEqual(result.returncode, 47, result.stderr)
        self.assertIn("Library asset is missing", result.stderr)
        self.assertNotIn("http://", result.stdout)
        self.assertEqual(stale.read_text(encoding="utf-8"), "stale browser Player")
        self.assertEqual(self.build_records(), [{
            "action": "serve", "options": ["--output", str(distribution)], "directory": str(self.repo),
        }])


if __name__ == "__main__":
    unittest.main()

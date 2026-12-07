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

from test_web_launcher import EXPECTED_SETTINGS


ROOT = Path(__file__).resolve().parents[2]
RECORD_BUILD = dedent("""\
    import json
    import os
    from pathlib import Path
    import sys
    import tomllib

    action, *options = sys.orig_argv[1:]
    native = "--message-format=json-render-diagnostics" in options
    record = {"action": action, "options": options, "directory": str(Path.cwd().resolve())}
    if native:
        record["target_dir"] = os.environ["CARGO_TARGET_DIR"]
        record["environment"] = os.environ["APP_TEST_SENTINEL"]
    else:
        config = Path(os.environ.get("TRUNK_CONFIG", "Trunk.toml")).resolve()
        config = config / "Trunk.toml" if config.is_dir() else config
        document = tomllib.loads(config.read_text(encoding="utf-8"))
        distribution = (config.parent / os.environ.get(
            "TRUNK_BUILD_DIST", document["build"]["dist"]
        )).resolve()
        record.update(distribution=str(distribution), watch=document["watch"],
                      headers=document["serve"]["headers"],
                      logging=os.environ.get("RUST_LOG"),
                      environment={key: os.environ[key] for key in os.environ["APP_TEST_WEB_KEYS"].split()})
    with open(os.environ["APP_TEST_BUILD_RECORD"], "a", encoding="utf-8") as stream:
        print(json.dumps(record), file=stream)
    if not native:
        print("Trunk stdout")
        print("Trunk stderr", file=sys.stderr)
    if action == "serve":
        print(f"http://127.0.0.1:{os.environ['TRUNK_SERVE_PORT']}/play/")
        sys.exit(int(os.environ["APP_TEST_LAUNCH_STATUS"]))
    if status := int(os.environ["APP_TEST_BUILD_STATUS"]):
        sys.exit(status)
    if native:
        for name, kind, path in (
            ("amiga-studio", "example", "wrong-example"),
            ("gui-inspector", "bin", "wrong-binary"),
            ("amiga-studio", "bin", os.environ["APP_TEST_EXECUTABLE"]),
        ):
            print(json.dumps({"reason": "compiler-artifact", "target": {"name": name, "kind": [kind]},
                              "executable": path}))
    else:
        distribution.mkdir(parents=True, exist_ok=True)
        (distribution / "index.html").write_text("new browser Player", encoding="utf-8")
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
        for source in ("tools/app.py", "tools/web.py", "Trunk.toml"):
            shutil.copyfile(ROOT / source, self.repo / source)
        if os.name == "nt":
            venv.EnvBuilder(with_pip=False).create(self.bin_dir)
            self.bin_dir /= "Scripts"
            for name in ("cargo.exe", "trunk.exe", "amiga-studio.exe"):
                shutil.copyfile(self.bin_dir / "python.exe", self.bin_dir / name)
            self.executable = self.bin_dir / "amiga-studio.exe"
        else:
            for name in ("cargo", "trunk", "amiga-studio"):
                # The child launcher runs the fixture script named by its first argument.
                child = self.bin_dir / name
                child.write_text(
                    '#!/bin/sh\nexport APP_TEST_SHELL_EXECUTABLE="$0"\n'
                    f'exec "{sys.executable}" "$@"\n',
                    encoding="utf-8",
                )
                child.chmod(0o755)
            self.executable = self.bin_dir / "amiga-studio"
        for action in ("build", "serve"):
            (self.repo / action).write_text(RECORD_BUILD, encoding="utf-8")
        self.build_record = root / "build.jsonl"
        self.launch_record = root / "launch.json"

    def invoke(self, *arguments, build_status=0, launch_status=0, **overrides):
        environment = {key: value for key, value in os.environ.items() if not key.startswith("TRUNK_")}
        environment.update({key: "caller value" for key in EXPECTED_SETTINGS})
        environment.update(
            PATH=str(self.bin_dir), CARGO_TARGET_DIR=str(self.target_dir), RUST_LOG="warn",
            APP_TEST_SENTINEL="caller value", APP_TEST_BUILD_STATUS=str(build_status),
            APP_TEST_LAUNCH_STATUS=str(launch_status), APP_TEST_EXECUTABLE=str(self.executable),
            APP_TEST_BUILD_RECORD=str(self.build_record), APP_TEST_LAUNCH_RECORD=str(self.launch_record),
            APP_TEST_WEB_KEYS=" ".join(EXPECTED_SETTINGS), **overrides,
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

    def assert_browser_build(self, record, action, distribution, *, logging="warn"):
        self.assertEqual(record, {
            "action": action, "options": ["--release", "--locked", "--no-sri"], "directory": str(self.repo),
            "distribution": str(distribution), "logging": logging, "environment": EXPECTED_SETTINGS,
            "watch": {"watch": ["crates/gui/src", "crates/gui/main.js", "crates/gui/machine_worker.js",
                                "crates/gui/host_bridge.js", "crates/gui/index.html"]},
            "headers": {"Cross-Origin-Opener-Policy": "same-origin", "Cross-Origin-Embedder-Policy": "require-corp"},
        })

    def test_browser_build_reports_default_and_overridden_distributions(self):
        config = self.repo / "custom config"
        config.mkdir()
        shutil.copyfile(self.repo / "Trunk.toml", config / "Trunk.toml")
        for directory, overrides in (
            (self.repo / ".agent/tmp/web-dist", {}),
            (config / "output override", {"TRUNK_CONFIG": config.name, "TRUNK_BUILD_DIST": "output override"}),
        ):
            with self.subTest(directory=directory):
                result = self.invoke("browser", "build", **overrides)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, f"Trunk stdout\n{directory}\n")
                self.assertEqual(result.stderr, "Trunk stderr\n")
                self.assertEqual((directory / "index.html").read_text(encoding="utf-8"), "new browser Player")
                build, = self.build_records()
                self.assert_browser_build(build, "build", directory)

    def test_browser_run_builds_before_serving_and_reports_the_server_url_and_exit_status(self):
        distribution = self.repo / "server distribution"
        result = self.invoke("browser", "run", TRUNK_BUILD_DIST=distribution.name,
                             TRUNK_SERVE_PORT="8189", launch_status=43)
        self.assertEqual(result.returncode, 43, result.stderr)
        self.assertIn("http://127.0.0.1:8189/play/", result.stdout)
        self.assertEqual(result.stderr, "Trunk stderr\n" * 2)
        build, serve = self.build_records()
        self.assert_browser_build(build, "build", distribution)
        self.assert_browser_build(serve, "serve", distribution, logging="warn,trunk::serve=info")

    def test_browser_build_failure_does_not_serve_stale_output(self):
        distribution = self.repo / "server distribution"
        distribution.mkdir()
        stale = distribution / "index.html"
        stale.write_text("stale browser Player", encoding="utf-8")
        result = self.invoke("browser", "run", TRUNK_BUILD_DIST=distribution.name, build_status=47)
        self.assertEqual(result.returncode, 47, result.stderr)
        self.assertNotIn("http://", result.stdout)
        self.assertEqual(stale.read_text(encoding="utf-8"), "stale browser Player")
        build, = self.build_records()
        self.assert_browser_build(build, "build", distribution)


if __name__ == "__main__":
    unittest.main()

"""Application commands build the intended target before launching it."""

import gzip
import hashlib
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
PROFILE_BYTES = b"known native PGO bytes"
PROFILE_DIGEST = hashlib.sha256(PROFILE_BYTES).hexdigest()
BUILD_SETTINGS = {
    "target": "x86_64-pc-windows-msvc",
    "compiler": {
        "release": "1.100.1",
        "commit-hash": "20ddd01716a87c0fcf06ae4752d85a4abc15bcdf",
        "LLVM version": "23.1.5",
    },
    "rustflags": ["-C", "link-arg=/STACK:8388608"],
    "linker": None,
    "artifact": {
        "package": "gui", "kind": "bin", "name": "amiga-studio",
        "cargo_profile": "release", "features": [],
    },
}
RECORD_SETTINGS = dedent("""\
    import json
    import os
    from pathlib import Path
    import sys

    arguments = sys.orig_argv[2:]
    output = Path(arguments[arguments.index("--target-dir") + 1])
    output.mkdir()
    settings = json.loads(os.environ["APP_TEST_CARGO_SETTINGS"])
    (output / "TARGET").write_text(settings["target"], encoding="utf-8")
    (output / "compiler").write_text(
        "\\n".join(f"{key}: {value}" for key, value in settings["compiler"].items()), encoding="utf-8")
    flags = os.environ.get("CARGO_ENCODED_RUSTFLAGS")
    if flags is None and "RUSTFLAGS" in os.environ:
        flags = "\\x1f".join(os.environ["RUSTFLAGS"].split())
    if flags is None:
        flags = "\\x1f".join(settings["rustflags"])
    (output / "CARGO_ENCODED_RUSTFLAGS").write_text(flags, encoding="utf-8")
    (output / "RUSTC_LINKER").write_text(settings["linker"] or "", encoding="utf-8")
    print(json.dumps({"reason": "build-script-executed", "out_dir": str(output)}))
""")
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
        "rustflags": os.environ.get("CARGO_ENCODED_RUSTFLAGS"),
    }
    with open(os.environ["APP_TEST_BUILD_RECORD"], "a", encoding="utf-8") as stream:
        print(json.dumps(record), file=stream)
    if status := int(os.environ["APP_TEST_BUILD_STATUS"]):
        sys.exit(status)
    features = options[options.index("--features") + 1].split(",") if "--features" in options else []
    for name, kind, path in (
        ("amiga-studio", "example", "wrong-example"),
        ("gui-inspector", "bin", "wrong-binary"),
        ("amiga-studio", "bin", os.environ["APP_TEST_EXECUTABLE"]),
    ):
        print(json.dumps({"reason": "compiler-artifact", "target": {"name": name, "kind": [kind]},
                          "executable": path, "features": features}))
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
        "build_rustflags": os.environ.get("CARGO_ENCODED_RUSTFLAGS"),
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
        for name in ("app.py", "native_release.py", "native_pgo.py", "repository.py"):
            shutil.copyfile(ROOT / "tools" / name, self.app.with_name(name))
        self.init_repository()
        (self.repo / "Cargo.lock").write_text("version = 4\n", encoding="ascii")
        self.store = self.app.parent / "native_profiles"
        self.store.mkdir()
        self.qualify(BUILD_SETTINGS)
        self.payload = self.store / f"{PROFILE_DIGEST}.profdata.gz"
        self.payload.write_bytes(gzip.compress(PROFILE_BYTES, mtime=0))
        self.cached_profile = (
            self.repo / ".agent/tmp/native-release-pgo/profiles" / PROFILE_DIGEST / "direct.profdata"
        )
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
        (self.repo / "check").write_text(RECORD_SETTINGS, encoding="utf-8")
        self.build_record = root / "build.jsonl"
        self.launch_record = root / "launch.json"

    def qualify(self, *settings):
        (self.store / "manifest.json").write_text(json.dumps({
            "schema": 1,
            "profiles": [{
                "format": "gzip", "sha256": PROFILE_DIGEST, "size": len(PROFILE_BYTES),
                "qualified_builds": list(settings),
            }],
        }), encoding="utf-8")

    def init_repository(self):
        environment = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
        environment.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
                           GIT_AUTHOR_NAME="Fixture", GIT_AUTHOR_EMAIL="fixture@example.invalid",
                           GIT_COMMITTER_NAME="Fixture", GIT_COMMITTER_EMAIL="fixture@example.invalid")

        def fixture_git(*args, input=None):
            return subprocess.check_output(
                ["git", *args], cwd=self.repo, env=environment, input=input, stderr=subprocess.PIPE,
            ).decode().strip()

        fixture_git("init", "--quiet", "--initial-branch=fixture", "--template=")
        tree = fixture_git("mktree", input=b"")
        self.revision = fixture_git("commit-tree", tree, "-m", "Launcher fixture")
        (self.repo / ".git/refs/heads/fixture").write_text(self.revision + "\n", encoding="ascii")
        (self.repo / ".git/info").mkdir(exist_ok=True)
        (self.repo / ".git/info/exclude").write_text("/.agent/tmp/\n__pycache__/\n", encoding="ascii")

    def invoke(self, *arguments, launcher=None, build_status=0, launch_status=0, **overrides):
        environment = {key: value for key, value in os.environ.items() if not key.startswith(("TRUNK_", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "GIT_"))}
        environment.update(
            PATH=os.pathsep.join((str(self.bin_dir), os.environ["PATH"])),
            CARGO_TARGET_DIR=str(self.target_dir), RUST_LOG="warn",
            APP_TEST_CARGO_SETTINGS=json.dumps(BUILD_SETTINGS),
            APP_TEST_SENTINEL="caller value", APP_TEST_BUILD_STATUS=str(build_status),
            APP_TEST_LAUNCH_STATUS=str(launch_status), APP_TEST_EXECUTABLE=str(self.executable),
            APP_TEST_BUILD_RECORD=str(self.build_record), APP_TEST_LAUNCH_RECORD=str(self.launch_record),
        )
        environment.update(overrides)
        self.build_record.unlink(missing_ok=True)
        self.launch_record.unlink(missing_ok=True)
        return subprocess.run(
            [sys.executable, *(launcher or (str(self.app),)), *arguments], cwd=self.caller, env=environment,
            capture_output=True, encoding="utf-8", timeout=15,
        )

    def build_records(self):
        return [json.loads(line) for line in self.build_record.read_text(encoding="utf-8").splitlines()]

    def assert_native_build(self, profile, features=()):
        options = ["-p", "gui", "--bin", "amiga-studio", "--profile", profile]
        flags = None
        if profile == "release":
            options.extend(("--message-format=json", "--target", "x86_64-pc-windows-msvc"))
            flags = "\x1f".join(("-C", "link-arg=/STACK:8388608", "-C", f"profile-use={self.cached_profile}"))
        else:
            options.append("--message-format=json-render-diagnostics")
        if features:
            options.extend(("--features", ",".join(features)))
        self.assertEqual(self.build_records(), [{
            "action": "build", "options": options, "directory": str(self.repo),
            "target_dir": str(self.target_dir), "environment": "caller value", "rustflags": flags,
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

    def test_native_build_uses_cargos_release_executable_and_records_its_profile(self):
        result = self.invoke("native", "build")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), str(self.executable))
        self.assert_native_build("release")
        self.assertFalse(self.launch_record.exists())
        self.assertEqual(self.cached_profile.read_bytes(), PROFILE_BYTES)
        marker = "Native PGO build record: "
        self.assertIn(marker, result.stderr)
        receipt_path = self.repo / result.stderr.split(marker)[1].strip()
        receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
        self.assertEqual(receipt["profile_sha256"], PROFILE_DIGEST)
        self.assertEqual(receipt["artifact_sha256"], hashlib.sha256(self.executable.read_bytes()).hexdigest())
        self.assertEqual(receipt["executable"], str(self.executable))
        self.assertEqual(receipt["source"]["revision"], self.revision)
        self.assertEqual(receipt["settings"], BUILD_SETTINGS)
        self.assertEqual(receipt["cargo_lock_sha256"],
                         hashlib.sha256((self.repo / "Cargo.lock").read_bytes()).hexdigest())

        result = self.invoke("native", "run", "--", "-c", RECORD_LAUNCH, launch_status=29,
                             RUSTFLAGS="-C link-arg=/STACK:8388608")
        self.assertEqual(result.returncode, 29, result.stderr)
        self.assert_native_build("release")
        launched = json.loads(self.launch_record.read_text(encoding="utf-8"))
        self.assertEqual(Path(launched["executable"]).resolve(), self.executable)
        self.assertIsNone(launched["build_rustflags"])

    def test_native_final_build_and_run_require_exact_release_profile_qualification(self):
        for action in ("build", "run"):
            with self.subTest(action=action):
                result = self.invoke("native", action, "--final")
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn("one qualified native PGO profile", result.stderr)
                self.assertFalse(self.build_record.exists())
                self.assertFalse(self.launch_record.exists())

        final_settings = BUILD_SETTINGS | {"artifact": BUILD_SETTINGS["artifact"] | {
            "features": ["final"],
        }}
        self.qualify(BUILD_SETTINGS, final_settings)
        result = self.invoke("native", "build", "--final")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), str(self.executable))
        self.assert_native_build("release", features=("final",))
        self.assertFalse(self.launch_record.exists())
        marker = "Native PGO build record: "
        self.assertIn(marker, result.stderr)
        receipt_path = self.repo / result.stderr.split(marker)[1].strip()
        receipt = json.loads(receipt_path.read_text(encoding="utf-8"))
        self.assertEqual(receipt["settings"], final_settings)
        self.assertEqual(receipt["profile_sha256"], PROFILE_DIGEST)

        result = self.invoke("native", "run", "--final", "--", "-c", RECORD_LAUNCH,
                             "--studio", "argument with spaces", launch_status=29)
        self.assertEqual(result.returncode, 29, result.stderr)
        self.assert_native_build("release", features=("final",))
        launched = json.loads(self.launch_record.read_text(encoding="utf-8"))
        self.assertEqual(Path(launched["executable"]).resolve(), self.executable)
        self.assertEqual(launched["arguments"], ["--studio", "argument with spaces"])

    def test_release_stops_before_cargo_build_when_the_qualified_payload_is_invalid(self):
        result = self.invoke("native", "build")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.cached_profile.read_bytes(), PROFILE_BYTES)

        for payload, diagnostic in (
            (gzip.compress(b"x" * len(PROFILE_BYTES)), "size or SHA-256 does not match"),
            (None, "Cannot read or cache native PGO profile"),
        ):
            with self.subTest(diagnostic=diagnostic):
                if payload is None:
                    self.payload.unlink()
                else:
                    self.payload.write_bytes(payload)
                result = self.invoke("native", "run", "--", "-c", RECORD_LAUNCH)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(diagnostic, result.stderr)
                self.assertIn(PROFILE_DIGEST, result.stderr)
                self.assertFalse(self.build_record.exists())
                self.assertFalse(self.launch_record.exists())

    def test_native_test_helper_uses_locked_release_with_requested_features(self):
        test_settings = BUILD_SETTINGS | {"artifact": BUILD_SETTINGS["artifact"] | {
            "features": ["native-app-tests"],
        }}
        self.qualify(BUILD_SETTINGS, test_settings)
        helper = self.repo / "tests/e2e/native_support.py"
        helper.parent.mkdir(parents=True)
        shutil.copyfile(ROOT / "tests/e2e/native_support.py", helper)
        launcher = ("-c", dedent("""\
            import sys

            sys.path.insert(0, sys.argv[1])
            from native_support import build_native

            print(build_native())
        """))
        result = self.invoke(str(helper.parent), launcher=launcher)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), str(self.executable))
        build, = self.build_records()
        self.assertEqual(build["options"], [
            "-p", "gui", "--bin", "amiga-studio", "--profile", "release", "--message-format=json",
            "--target", test_settings["target"], "--features", "native-app-tests", "--locked",
        ])
        self.assertEqual(build["rustflags"],
                         f"-C\x1flink-arg=/STACK:8388608\x1f-C\x1fprofile-use={self.cached_profile}")
        marker = "Native PGO build record: "
        receipt = json.loads((self.repo / result.stderr.split(marker)[1].strip()).read_text(encoding="utf-8"))
        self.assertEqual(receipt["settings"], test_settings)
        self.assertEqual(receipt["profile_sha256"], PROFILE_DIGEST)

    def test_release_stops_before_cargo_build_when_effective_settings_are_unqualified(self):
        for overrides in (
            {"RUSTFLAGS": "-C opt-level=2"},
            {"APP_TEST_CARGO_SETTINGS": json.dumps(BUILD_SETTINGS | {"target": "x86_64-unknown-linux-gnu"})},
            {"APP_TEST_CARGO_SETTINGS": json.dumps(BUILD_SETTINGS | {
                "compiler": BUILD_SETTINGS["compiler"] | {"release": "1.100.2"},
            })},
        ):
            with self.subTest(overrides=overrides):
                result = self.invoke("native", "build", **overrides)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn("one qualified native PGO profile", result.stderr)
                self.assertFalse(self.build_record.exists())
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
                             "--output", "../custom output")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), str(distribution))
        self.assertEqual(self.build_records(), [{
            "action": "build", "options": [str(game), "--output", str(distribution)],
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

    def test_browser_final_forwards_the_feature_with_the_selected_game_and_output(self):
        game = self.caller.parent / "Amiga Library/My Game"
        distribution = self.caller / "dist/my-game-local"
        for action, web_action, port, output in (
            ("build", "build", [], str(distribution)),
            ("run", "serve", ["--port", "8189"], "http://127.0.0.1:8189/"),
        ):
            with self.subTest(action=action):
                result = self.invoke("browser", action, "../Amiga Library/My Game", "--output",
                                     "./dist/my-game-local", *port, "--final")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.strip(), output)
                self.assertEqual(self.build_records(), [{
                    "action": web_action,
                    "options": [str(game), "--output", str(distribution), *port, "--features", "final"],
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

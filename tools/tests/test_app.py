"""Application commands build the intended target before launching it."""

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
    import hashlib
    import json
    import os
    from pathlib import Path
    import sys
    import shutil
    action, *options = sys.orig_argv[1:]
    record = {
        "action": action, "options": options, "directory": str(Path.cwd().resolve()),
        "target_dir": os.environ["CARGO_TARGET_DIR"],
        "build_dir": os.environ.get("CARGO_BUILD_BUILD_DIR"),
        "environment": os.environ["APP_TEST_SENTINEL"],
        "rustflags": os.environ.get("CARGO_ENCODED_RUSTFLAGS"),
        "lto": os.environ.get("CARGO_PROFILE_RELEASE_LTO"),
        "wrappers": {key: os.environ.get(key) for key in (
            "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
        )},
    }
    with open(os.environ["APP_TEST_BUILD_RECORD"], "a", encoding="utf-8") as stream:
        print(json.dumps(record), file=stream)
    if status := int(os.environ["APP_TEST_BUILD_STATUS"]):
        sys.exit(status)
    features = options[options.index("--features") + 1].split(",") if "--features" in options else []
    profile = options[options.index("--profile") + 1]
    executable = Path(os.environ["APP_TEST_EXECUTABLE"])
    fresh = False
    if "final" in features:
        output = Path(record["target_dir"])
        output.mkdir()
        selected = output / executable.name
        shutil.copy2(executable, selected)
        if os.name == "nt":
            shutil.copyfile(executable.parent.parent / "pyvenv.cfg", output / "pyvenv.cfg")
        executable = selected
        flags = record["rustflags"].split("\x1f")
        if failure := os.environ.get("APP_TEST_LINK_FAILURE"):
            if failure == "lockfile":
                Path("Cargo.lock").write_text("changed lockfile", encoding="utf-8")
            if failure == "source":
                Path("changed.rs").write_text("changed source", encoding="utf-8")
            if failure == "profile":
                path = Path(flags[-1].removeprefix("profile-use="))
                path.write_bytes(b"x" * len(path.read_bytes()))
        print(f"Running `rustc --crate-name amiga_studio --emit=dep-info,link -C lto=fat -C {flags[-1]}`",
              file=sys.stderr)
    elif profile == "release":
        executable = Path(record["target_dir"]) / executable.name
        fresh = (os.environ.get("APP_TEST_CARGO_FRESH") == "1"
                 and not Path(record["build_dir"]).name.startswith("recovery-"))
        if not fresh:
            executable.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(os.environ["APP_TEST_RELEASE_EXECUTABLE"], executable)
            executable.chmod(0o755)
            source = Path.cwd() / "native source.rs"
            payload = hashlib.sha256(source.read_bytes() + ",".join(features).encode()).hexdigest()
            with executable.open("ab") as stream:
                stream.write(f"\\n# {payload}\\n".encode())
            output, dependency = (str(path).replace(" ", "\\\\ ") for path in (executable, source))
            executable.with_suffix(".d").write_text(f"{output}: {dependency}\\n", encoding="utf-8")
    for name, kind, path in (
        ("amiga-studio", "example", "wrong-example"),
        ("gui-inspector", "bin", "wrong-binary"),
        ("amiga-studio", "bin", str(executable)),
    ):
        print(json.dumps({"reason": "compiler-artifact", "target": {"name": name, "kind": [kind]},
                          "executable": path, "features": features, "fresh": fresh, "profile": {
                              "opt_level": "3" if profile == "release" else "0",
                          }}))
""")
RECORD_TRAINING = dedent("""\
    import json
    import os

    from tools.native_pgo import direct_pgo_environment, sha256, source_identity
    from types import SimpleNamespace

    def train(root, directory, *, target):
        settings = json.loads(os.environ["APP_TEST_TRAINING_SETTINGS"])
        settings.pop("artifact")
        if target is not None or not settings["target"].endswith("-windows-msvc"):
            raise ValueError("Native Final requires Windows and a Windows MSVC target.")
        profile = directory / "emulator.profdata"
        profile.write_bytes(b"known native PGO bytes")
        report = {
            "schema": 1, "status": "passed", "recipe": "full-native-62", "source": source_identity(root, {}),
            "cargo_lock_sha256": sha256(root / "Cargo.lock"),
            "profile": {"path": profile.relative_to(root).as_posix(), "size": profile.stat().st_size,
                        "sha256": sha256(profile)},
        }
        (directory / "training.json").write_text(json.dumps(report), encoding="utf-8")
        corruption = os.environ.get("APP_TEST_TRAINING_CORRUPTION")
        if corruption == "missing":
            profile.unlink()
        if corruption == "same-size":
            profile.write_bytes(b"x" * profile.stat().st_size)
        return SimpleNamespace(settings=settings, target=settings["target"],
                               environment_base=direct_pgo_environment()), report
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
    print("launcher stdout")
    print("launcher stderr", file=sys.stderr)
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
        for name in ("app.py", "application_build_lock.py", "native_release.py", "native_pgo.py", "repository.py"):
            shutil.copyfile(ROOT / "tools" / name, self.app.with_name(name))
        self.init_repository()
        (self.repo / "Cargo.lock").write_text("version = 4\n", encoding="ascii")
        self.native_source = self.repo / "native source.rs"
        self.native_source.write_text("fn main() {}\n", encoding="ascii")
        trainer = self.app.parent / "verify/native_pgo_training.py"
        trainer.parent.mkdir()
        trainer.write_text(RECORD_TRAINING, encoding="utf-8")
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
        self.release_executable = Path(sys._base_executable) if os.name == "nt" else self.executable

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
        environment = {key: value for key, value in os.environ.items()
                       if not key.startswith(("TRUNK_", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "GIT_", "CARGO_PROFILE_"))}
        environment.update(
            PATH=os.pathsep.join((str(self.bin_dir), str(self.release_executable.parent), os.environ["PATH"])),
            CARGO_TARGET_DIR=str(self.target_dir), RUST_LOG="warn",
            APP_TEST_CARGO_SETTINGS=json.dumps(BUILD_SETTINGS), APP_TEST_TRAINING_SETTINGS=json.dumps(BUILD_SETTINGS),
            APP_TEST_SENTINEL="caller value", APP_TEST_BUILD_STATUS=str(build_status),
            APP_TEST_LAUNCH_STATUS=str(launch_status), APP_TEST_EXECUTABLE=str(self.executable),
            APP_TEST_RELEASE_EXECUTABLE=str(self.release_executable),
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

    def assert_native_build(self, profile, features=(), *, locked=False, final_directory=None, snapshot=None):
        options = ["-p", "gui", "--bin", "amiga-studio", "--profile", profile]
        flags = lto = None
        directory = self.target_dir
        if profile == "release":
            options.extend(("--message-format=json", "--target", BUILD_SETTINGS["target"]))
            flags = "-C\x1flink-arg=/STACK:8388608"
            lto = "off"
        else:
            options.append("--message-format=json-render-diagnostics")
        if features:
            options.extend(("--features", ",".join(features)))
        if locked:
            options.append("--locked")
        if final_directory is not None:
            lto = "fat"
            directory = final_directory / "studio-target"
            flags += f"\x1f-C\x1fprofile-use={final_directory / 'emulator.profdata'}"
            options.append("-vv")
        record, = self.build_records()
        build_dir = record.pop("build_dir")
        if profile == "release" and final_directory is None:
            directory = Path(record["target_dir"])
            self.assertEqual(directory.parent.parent, self.repo / ".agent/tmp/application-builds/native")
            self.assertEqual(directory.name, "cargo-target")
            self.assertEqual(build_dir, str(self.target_dir))
            if snapshot is not None:
                self.assertEqual(snapshot.parent.parent, directory.parent.parent / "snapshots")
        if final_directory is not None:
            self.assertEqual(set(record.pop("wrappers").values()), {""})
        else:
            record.pop("wrappers")
        self.assertEqual(record, {
            "action": "build", "options": options, "directory": str(self.repo),
            "target_dir": str(directory), "environment": "caller value", "rustflags": flags, "lto": lto,
        })

    def read_receipt(self, result, prefix):
        marker = next(line for line in result.stderr.splitlines() if line.startswith(prefix))
        path = self.repo / marker.removeprefix(prefix)
        return path, json.loads(path.read_text(encoding="utf-8"))

    def assert_source(self, record):
        names = subprocess.check_output(["git", "ls-files", "--others", "--exclude-standard", "-z"], cwd=self.repo)
        digest = hashlib.sha256()
        for name in sorted(name for name in names.split(b"\0") if name and name != b"Cargo.lock"):
            digest.update(name + b"\0")
            digest.update(hashlib.sha256((self.repo / name.decode()).read_bytes()).hexdigest().encode())
        self.assertEqual(record["source"], {"revision": self.revision, "worktree_sha256": digest.hexdigest()})
        self.assertEqual(record["cargo_lock_sha256"], hashlib.sha256((self.repo / "Cargo.lock").read_bytes()).hexdigest())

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

    def test_native_build_uses_cargos_release_executable_and_records_ordinary_settings(self):
        result = self.invoke("native", "build")
        self.assertEqual(result.returncode, 0, result.stderr)
        executable = Path(result.stdout.strip())
        self.assert_native_build("release", snapshot=executable)
        self.assertFalse(self.launch_record.exists())
        _, receipt = self.read_receipt(result, "Native build record: ")
        self.assertEqual(receipt["sha256"], hashlib.sha256(executable.read_bytes()).hexdigest())
        self.assertEqual(receipt["executable"], executable.relative_to(self.repo).as_posix())
        self.assert_source(receipt)
        self.assertEqual(receipt["lto"], "off")
        self.assertEqual(receipt["profile"], {"opt_level": "3"})
        self.assertEqual(receipt["pgo"], {"mode": "off", "profile_sha256": None,
                                          "settings": {**BUILD_SETTINGS, "lto": "off"}})

        result = self.invoke("native", "run", "--", "-c", RECORD_LAUNCH, launch_status=29,
                             RUSTFLAGS="-C link-arg=/STACK:8388608", APP_TEST_CARGO_FRESH="1")
        self.assertEqual(result.returncode, 29, result.stderr)
        self.assertIn("Native executable: fresh in Cargo", result.stderr)
        self.assertEqual(result.stdout.strip(), "launcher stdout")
        self.assertIn("launcher stderr", result.stderr)
        self.assert_native_build("release", snapshot=executable)
        launched = json.loads(self.launch_record.read_text(encoding="utf-8"))
        self.assertEqual(Path(launched["executable"]).resolve(), executable)
        self.assertEqual(launched["arguments"], [])
        self.assertIsNone(launched["build_rustflags"])

    def test_native_builds_keep_separate_stable_snapshots_for_test_support(self):
        snapshots = []
        targets = []
        expected = []
        for options, features in (((), ()), (("--test-support",), ("native-app-tests",))):
            result = self.invoke("native", "build", *options)
            self.assertEqual(result.returncode, 0, result.stderr)
            snapshot = Path(result.stdout.strip())
            self.assert_native_build("release", features, snapshot=snapshot)
            _, receipt = self.read_receipt(result, "Native build record: ")
            build_output = Path(self.build_records()[0]["target_dir"]) / snapshot.name
            self.assertEqual(snapshot.read_bytes(), build_output.read_bytes())
            self.assertEqual(snapshot.parent.name, hashlib.sha256(snapshot.read_bytes()).hexdigest())
            self.assertEqual(snapshot.parent.name, receipt["sha256"])
            self.assertEqual(receipt["pgo"]["settings"]["artifact"]["features"], list(features))
            snapshots.append(snapshot)
            targets.append(build_output.parent)
            expected.append(snapshot.read_bytes())
        self.assertNotEqual(snapshots[0], snapshots[1])
        self.assertNotEqual(targets[0], targets[1])
        self.assertNotEqual(expected[0], expected[1])

        for options, snapshot, original in zip(((), ("--test-support",)), snapshots, expected):
            result = self.invoke("native", "build", *options, APP_TEST_CARGO_FRESH="1")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("Native executable: fresh in Cargo", result.stderr)
            self.assertEqual(Path(result.stdout.strip()), snapshot)
            self.assertEqual(len(self.build_records()), 1)
            self.assertEqual(snapshot.read_bytes(), original)

    def test_native_build_restores_snapshot_from_verified_fresh_cargo_output(self):
        result = self.invoke("native", "build")
        self.assertEqual(result.returncode, 0, result.stderr)
        snapshot = Path(result.stdout.strip())
        original = snapshot.read_bytes()
        for replacement in (None, b"x" * len(original)):
            with self.subTest(missing=replacement is None):
                if replacement is None:
                    snapshot.unlink()
                else:
                    snapshot.write_bytes(replacement)
                result = self.invoke("native", "build", APP_TEST_CARGO_FRESH="1")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn("Native executable: fresh in Cargo", result.stderr)
                self.assertEqual(Path(result.stdout.strip()), snapshot)
                self.assertEqual(len(self.build_records()), 1)
                self.assertEqual(snapshot.read_bytes(), original)

    def test_native_build_rebuilds_when_fresh_cargo_output_has_changed_inputs(self):
        result = self.invoke("native", "build")
        self.assertEqual(result.returncode, 0, result.stderr)
        old_snapshot = Path(result.stdout.strip())
        old_bytes = old_snapshot.read_bytes()
        original_times = self.native_source.stat()
        self.native_source.write_text("fn main() { /* changed */ }\n", encoding="ascii")
        os.utime(self.native_source, ns=(original_times.st_atime_ns, original_times.st_mtime_ns))

        result = self.invoke("native", "build", APP_TEST_CARGO_FRESH="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Native executable: compiled by Cargo", result.stderr)
        initial, rebuild = self.build_records()
        self.assertEqual(initial["build_dir"], str(self.target_dir))
        self.assertEqual(initial["target_dir"], rebuild["target_dir"])
        self.assertTrue(Path(rebuild["build_dir"]).name.startswith("recovery-"))
        snapshot = Path(result.stdout.strip())
        self.assertEqual(old_snapshot.read_bytes(), old_bytes)
        self.assertNotEqual(snapshot.read_bytes(), old_bytes)
        expected_payload = hashlib.sha256(self.native_source.read_bytes()).hexdigest().encode()
        self.assertTrue(snapshot.read_bytes().endswith(b"\n# " + expected_payload + b"\n"))
        _, receipt = self.read_receipt(result, "Native build record: ")
        self.assert_source(receipt)
        self.assertEqual(receipt["sha256"], hashlib.sha256(snapshot.read_bytes()).hexdigest())

    def test_native_build_recovers_fresh_output_when_previous_metadata_is_invalid(self):
        result = self.invoke("native", "build")
        self.assertEqual(result.returncode, 0, result.stderr)
        snapshot = Path(result.stdout.strip())
        cargo_output = Path(self.build_records()[0]["target_dir"])
        latest = cargo_output.parent / "latest.json"
        latest.write_text("null", encoding="utf-8")
        result = self.invoke("native", "build", APP_TEST_CARGO_FRESH="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Native executable: compiled by Cargo", result.stderr)
        self.assertEqual(len(self.build_records()), 2)
        self.assertEqual(Path(result.stdout.strip()), snapshot)
        self.assertEqual(json.loads(latest.read_text(encoding="utf-8"))["sha256"], snapshot.parent.name)

    def test_native_final_build_and_run_use_their_own_fresh_training_output(self):
        outputs = []
        for action in ("build", "run"):
            with self.subTest(action=action):
                arguments = ("--", "-c", RECORD_LAUNCH, "--studio", "argument with spaces") if action == "run" else ()
                result = self.invoke("native", action, "--final", *arguments, launch_status=29,
                                     RUSTC_WRAPPER="fixture wrapper", RUSTC_WORKSPACE_WRAPPER="workspace wrapper",
                                     CARGO_BUILD_RUSTC_WRAPPER="Cargo wrapper",
                                     CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER="Cargo workspace wrapper")
                self.assertEqual(result.returncode, 29 if action == "run" else 0, result.stderr)
                path, receipt = self.read_receipt(result, "Native Final build record: ")
                directory = path.parent
                outputs.append(directory)
                profile = directory / "emulator.profdata"
                training = directory / "training.json"
                executable = directory / "studio-target" / self.executable.name
                self.assert_native_build("release", ("final",), locked=True, final_directory=directory)
                self.assertEqual(profile.read_bytes(), PROFILE_BYTES)
                self.assertEqual(receipt["profile"], {"path": profile.relative_to(self.repo).as_posix(),
                                                      "size": len(PROFILE_BYTES), "sha256": PROFILE_DIGEST})
                self.assertEqual(receipt["training_report_sha256"], hashlib.sha256(training.read_bytes()).hexdigest())
                for key, value in json.loads(training.read_bytes()).items():
                    self.assertEqual(receipt[key], value)
                self.assert_source(receipt)
                self.assertEqual(receipt["executable"], executable.relative_to(self.repo).as_posix())
                self.assertEqual(receipt["artifact_sha256"], hashlib.sha256(executable.read_bytes()).hexdigest())
                self.assertEqual(receipt["pgo"]["profile_sha256"], PROFILE_DIGEST)
                self.assertEqual(receipt["pgo"]["mode"], "profile-use")
                self.assertEqual(receipt["cargo_profile"], {"opt_level": "3"})
                self.assertEqual(receipt["settings"], {**BUILD_SETTINGS, "lto": "fat", "artifact": {
                    **BUILD_SETTINGS["artifact"], "features": ["final"],
                }})
                if action == "build":
                    self.assertEqual(result.stdout.strip(), str(executable))
                    self.assertFalse(self.launch_record.exists())
                else:
                    launched = json.loads(self.launch_record.read_text(encoding="utf-8"))
                    self.assertEqual(Path(launched["executable"]).resolve(), executable)
                    self.assertEqual(launched["arguments"], ["--studio", "argument with spaces"])
        self.assertEqual(len(set(outputs)), 2)

    def assert_final_failure(self, result, reason, *, compiled=False):
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(reason, result.stderr)
        self.assertIn("Native Final build failed. See", result.stderr)
        self.assertEqual(self.build_record.exists(), compiled)
        self.assertTrue(self.executable.is_file())
        self.assertFalse(self.launch_record.exists())
        self.assertFalse(list(self.repo.glob(".agent/tmp/native-build/final/*/native-final.json")))

    def test_native_final_rejects_missing_or_same_size_corrupt_merged_profile(self):
        for corruption in ("missing", "same-size"):
            with self.subTest(corruption=corruption):
                result = self.invoke("native", "run", "--final", "--", "-c", RECORD_LAUNCH,
                                     APP_TEST_TRAINING_CORRUPTION=corruption)
                self.assert_final_failure(result, "The merged profile changed before Native Final compilation.")

    def test_native_final_rejects_changed_settings_before_linking(self):
        for settings in ({"rustflags": ["-C", "opt-level=2"]}, {"target": "aarch64-pc-windows-msvc"},
                         {"compiler": {**BUILD_SETTINGS["compiler"], "release": "1.100.2"}},
                         {"linker": "fixture-link.exe"}):
            with self.subTest(settings=settings):
                result = self.invoke("native", "run", "--final", "--", "-c", RECORD_LAUNCH,
                                     APP_TEST_CARGO_SETTINGS=json.dumps({**BUILD_SETTINGS, **settings}))
                self.assert_final_failure(result, "Cargo selected different compiler, target, Rust flags or linker")

    def test_native_final_checks_build_inputs_after_linking(self):
        for changed in ("source", "lockfile", "profile"):
            with self.subTest(changed=changed):
                result = self.invoke("native", "run", "--final", "--", "-c", RECORD_LAUNCH,
                                     APP_TEST_LINK_FAILURE=changed)
                diagnostic = "merged profile changed" if changed == "profile" else "source or Cargo.lock changed"
                self.assert_final_failure(result, diagnostic, compiled=True)

    def test_native_final_rejects_incompatible_profile_and_unsupported_target(self):
        result = self.invoke("native", "build", "--final", "--profile", "dev")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("Native Final requires the release profile", result.stderr)
        self.assertFalse(self.build_record.exists())
        result = self.invoke("native", "run", "--final", "--", "-c", RECORD_LAUNCH,
                             APP_TEST_TRAINING_SETTINGS=json.dumps({**BUILD_SETTINGS, "target": "x86_64-pc-windows-gnu"}))
        self.assert_final_failure(result, "requires Windows and a Windows MSVC target")

    def test_native_test_helper_uses_locked_release_with_requested_features(self):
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
        executable = Path(result.stdout.strip())
        self.assert_native_build("release", ("native-app-tests",), locked=True, snapshot=executable)
        _, receipt = self.read_receipt(result, "Native build record: ")
        self.assertEqual(receipt["pgo"]["settings"], {**BUILD_SETTINGS, "lto": "off", "artifact": {
            **BUILD_SETTINGS["artifact"], "features": ["native-app-tests"],
        }})
        self.assertIsNone(receipt["pgo"]["profile_sha256"])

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

    def test_browser_final_forwards_the_flag_with_the_selected_game_and_output(self):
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
                    "options": [str(game), "--output", str(distribution), *port, "--final"],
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

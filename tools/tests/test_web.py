"""Exercise the browser launcher and its child process contracts."""

from contextlib import redirect_stderr, redirect_stdout
import errno
from hashlib import sha256
from io import StringIO
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from textwrap import dedent
import unittest
from unittest.mock import patch
from urllib.request import urlopen
import venv


TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import web

LAUNCHER = TOOLS / "web.py"
EXAMPLE_LIBRARY = Path("examples/disk-patrol")
DEMO_DISK = Path("Disk Patrol/disks/Disk Patrol.adf")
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
    "CARGO_ENCODED_RUSTFLAGS": "caller flags",
    "TRUNK_CONFIG": "unrelated.toml",
    "TRUNK_BUILD_EXAMPLE": "unrelated_worker",
    "TRUNK_BUILD_FEATURES": "unrelated-feature",
    "TRUNK_BUILD_DIST": "unrelated output",
    "TRUNK_BUILD_FILEHASH": "true",
    "AMIGA_WEB_PACKAGE": "a different Library game",
}
RECORD_TRUNK = dedent("""\
    import json
    import os
    from pathlib import Path
    import sys

    arguments = sys.argv[1:]
    names = os.environ["WEB_TEST_KEYS"].split()
    Path(os.environ["WEB_TEST_RECORD"]).write_text(json.dumps({
        "directory": str(Path.cwd().resolve()),
        "arguments": arguments,
        "environment": {name: os.environ.get(name) for name in names},
    }), encoding="utf-8")
    print("Trunk stdout")
    print("Trunk stderr", file=sys.stderr)
    status = int(os.environ["WEB_TEST_EXIT"])
    if status:
        sys.exit(status)

    output = Path(arguments[arguments.index("--dist") + 1])
    output.mkdir()
    frame = os.environ.get("AMIGA_WEB_PACKAGE")
    data = Path(frame).read_bytes() if frame else b"engine wasm"
    (output / "index.html").write_text("<script src='main.js'></script>", encoding="utf-8")
    (output / "main.js").write_text("import './gui.js'", encoding="utf-8")
    (output / "machine_worker.js").write_text("import './gui.js'", encoding="utf-8")
    (output / "gui.js").write_text("const module = 'gui_bg.wasm';", encoding="utf-8")
    (output / "gui_bg.wasm").write_bytes(data)
""")
RECORD_CARGO = dedent("""\
    from hashlib import sha256
    import json
    import os
    from pathlib import Path
    import sys

    arguments = sys.argv[1:]
    Path(os.environ["WEB_TEST_CARGO"]).write_text(json.dumps({
        "directory": str(Path.cwd().resolve()),
        "arguments": arguments,
        "toolchain": os.environ.get("RUSTUP_TOOLCHAIN"),
        "inherited_package": os.environ.get("AMIGA_WEB_PACKAGE"),
    }), encoding="utf-8")
    game, frame, *receipt = map(Path, arguments[arguments.index("--") + 1:])
    asset = next(game.glob("disks/*.adf"), game / "disks/board.adf")
    if not asset.is_file():
        print(f"Disk board (board.adf) is invalid: {asset} is missing", file=sys.stderr)
        sys.exit(17)
    contents = asset.read_bytes()
    frame.write_bytes(contents)
    if receipt:
        receipt[0].write_text(json.dumps({
            "game_id": "test-board",
            "rom_sha256": sha256(b"test ROM").hexdigest(),
            "disks": [{"id": "board", "filename": "board.adf", "sha256": sha256(contents).hexdigest()}],
        }), encoding="utf-8")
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
    try:
        runpy.run_path(launcher, run_name="__main__")
    finally:
        Path(record).write_text(json.dumps({
            "directory": str(directory),
            "directory_unchanged": Path.cwd().resolve() == directory,
            "environment_unchanged": os.environ == environment,
        }), encoding="utf-8")
""")


class LocalServerStartup(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory(prefix="local browser server "))
        self.site = Path(directory).resolve() / "site"

    def test_local_socket_errors_report_the_failed_port_and_preserve_the_site(self):
        access_denied = OSError("Fixture socket access denied")
        access_denied.winerror = 10013
        windows_address_in_use = OSError("Fixture Windows address in use")
        windows_address_in_use.winerror = 10048
        address_in_use = OSError(errno.EADDRINUSE, "Fixture address in use")
        address_unavailable = OSError(errno.EADDRNOTAVAIL, "Fixture address not available")
        cases = (
            (access_denied, {}, [], 8080, 8081),
            (address_in_use, {"TRUNK_SERVE_PORT": "8123"}, ["--port", "8081"], 8081, 8082),
            (windows_address_in_use, {"TRUNK_SERVE_PORT": "8123"}, [], 8123, 8081),
            (address_unavailable, {}, [], 8080, None),
        )
        contents = b"fixture browser site"

        def build(destination, **_):
            destination.mkdir(exist_ok=True)
            (destination / "index.html").write_bytes(contents)

        for error, environment, port_args, port, alternate_port in cases:
            with self.subTest(error=error, port=port):
                # Each attempt must publish its own site before opening the port.
                index = self.site / "index.html"
                index.unlink(missing_ok=True)

                def start_server(address, handler):
                    self.assertEqual(address, ("127.0.0.1", port))
                    self.assertEqual(index.read_bytes(), contents)
                    raise error

                stdout, stderr = StringIO(), StringIO()
                with (
                    patch.dict(os.environ, environment, clear=True),
                    patch.object(web, "build_site", side_effect=build),
                    patch.object(web, "ThreadingHTTPServer", side_effect=start_server) as start,
                    redirect_stdout(stdout),
                    redirect_stderr(stderr),
                ):
                    status = web.main(["serve", "--output", str(self.site), *port_args])

                self.assertEqual(status, 1)
                start.assert_called_once()
                self.assertEqual(index.read_bytes(), contents)
                self.assertEqual(stdout.getvalue(), "")
                message = stderr.getvalue()
                if alternate_port is None:
                    self.assertEqual(message, f"{error}\n")
                else:
                    self.assertEqual(message.count(str(error)), 1)
                    self.assertIn(f"127.0.0.1:{port}.", message)
                    self.assertIn(f"`python tools/app.py browser run --port {alternate_port}`", message)
                    self.assertIn("Keep any game directory and `--output` arguments from your original command.",
                                  message)

    def test_site_preparation_error_does_not_suggest_a_port_or_start_a_server(self):
        error = OSError("Fixture game preparation denied")
        error.winerror = 10013
        stdout, stderr = StringIO(), StringIO()
        with (
            patch.dict(os.environ, {}, clear=True),
            patch.object(web, "prepare_game", side_effect=error) as prepare,
            patch.object(web, "ThreadingHTTPServer") as start,
            redirect_stdout(stdout),
            redirect_stderr(stderr),
        ):
            status = web.main(["serve", "--output", str(self.site)])

        self.assertEqual(status, 1)
        prepare.assert_called_once()
        start.assert_not_called()
        self.assertEqual(stdout.getvalue(), "")
        self.assertEqual(stderr.getvalue(), f"{error}\n")


class WebLauncherContracts(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(tempfile.TemporaryDirectory(prefix="web launcher "))
        root = Path(directory).resolve()
        self.repo = root / "checkout"
        self.caller = root / "caller"
        self.bin_dir = root / "bin"
        self.launcher = self.repo / "tools/web.py"
        self.trunk_record = root / "trunk.json"
        self.cargo_record = root / "cargo.json"
        self.caller_record = root / "caller.json"
        self.distribution = root / "site output"
        self.game = root / "Library outside checkout/Distinct game"
        self.disk = self.game / "disks/board.adf"
        self.demo = self.repo / EXAMPLE_LIBRARY / "Disk Patrol"
        for path in (self.launcher.parent, self.caller, self.bin_dir, self.disk.parent):
            path.mkdir(parents=True)
        shutil.copyfile(LAUNCHER, self.launcher)
        shutil.copytree(TOOLS.parent / EXAMPLE_LIBRARY, self.repo / EXAMPLE_LIBRARY)
        self.demo_disk = (TOOLS.parent / EXAMPLE_LIBRARY / DEMO_DISK).read_bytes()

    def install_recording_children(self):
        # Python executes the fixture script named by the first argument.
        if os.name == "nt":
            venv.EnvBuilder(with_pip=False).create(self.bin_dir)
            self.bin_dir /= "Scripts"
        for name in ("cargo", "trunk"):
            if os.name == "nt":
                shutil.copyfile(self.bin_dir / "python.exe", self.bin_dir / f"{name}.exe")
            else:
                child = self.bin_dir / name
                child.write_text(f'#!/bin/sh\nexec "{sys.executable}" "$@"\n', encoding="utf-8")
                child.chmod(0o755)
        (self.repo / "build").write_text(RECORD_TRUNK, encoding="utf-8")
        (self.repo / "run").write_text(RECORD_CARGO, encoding="utf-8")

    def invocation(self, arguments, *, status=0, record_caller=False):
        keys = {*CALLER_SETTINGS, *EXPECTED_SETTINGS, "WEB_TEST_SENTINEL", "CARGO_TARGET_DIR",
                "CARGO_BUILD_BUILD_DIR", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"}
        env = {name: value for name, value in os.environ.items() if name not in keys}
        env.update(
            PATH=str(self.bin_dir),
            WEB_TEST_KEYS=" ".join(sorted(keys)),
            WEB_TEST_RECORD=str(self.trunk_record),
            WEB_TEST_CARGO=str(self.cargo_record),
            WEB_TEST_EXIT=str(status),
            WEB_TEST_SENTINEL="caller value",
            **CALLER_SETTINGS,
        )
        self.trunk_record.unlink(missing_ok=True)
        self.cargo_record.unlink(missing_ok=True)
        command = [sys.executable, str(self.launcher), *map(str, arguments)]
        if record_caller:
            command = [sys.executable, "-c", RECORD_CALLER, str(self.launcher),
                       str(self.caller_record), *map(str, arguments)]
        return command, {"cwd": self.caller, "env": env, "text": True, "encoding": "utf-8"}

    def invoke(self, arguments, **options):
        command, settings = self.invocation(arguments, **options)
        return subprocess.run(command, **settings, capture_output=True, timeout=15)

    def child_record(self):
        return json.loads(self.trunk_record.read_text(encoding="utf-8"))

    def assert_application_build(self, child, destination, *, features=None):
        self.assertEqual(child["directory"], str(self.repo))
        expected_dist = Path(child["arguments"][4])
        self.assertEqual(expected_dist.name, "site")
        self.assertEqual(expected_dist.parent.parent, destination.parent)
        expected = ["--release", "--locked", "--no-sri", "--dist", str(expected_dist),
                    "--config", str(self.repo / "Trunk.toml")]
        if features:
            expected += ["--features", features]
        self.assertEqual(child["arguments"], [*expected, str(self.repo / "crates/gui/index.html")])
        environment = child["environment"]
        self.assertEqual({name: environment[name] for name in EXPECTED_SETTINGS}, EXPECTED_SETTINGS)
        for setting in CALLER_SETTINGS.keys() - EXPECTED_SETTINGS.keys() - {"AMIGA_WEB_PACKAGE"}:
            self.assertIsNone(environment[setting])
        self.assertEqual(environment["WEB_TEST_SENTINEL"], "caller value")

    def assert_package_build(self, child, game, *, receipt=False):
        environment = child["environment"]
        frame = Path(environment["AMIGA_WEB_PACKAGE"])
        self.assertEqual(frame.parent, Path(child["arguments"][4]).parent)
        self.assertEqual(environment["CARGO_TARGET_DIR"], str(frame.parent / "target"))
        self.assertEqual(environment["CARGO_BUILD_BUILD_DIR"],
                         str(self.repo / ".agent/tmp/web-package-intermediates"))
        self.assertEqual(environment["RUSTC_WRAPPER"], "")
        self.assertEqual(environment["RUSTC_WORKSPACE_WRAPPER"], "")
        arguments = ["--locked", "--quiet", "-p", "gui", "--bin", "browser-package",
                     "--", str(game), str(frame)]
        if receipt:
            arguments.append(str(frame.parent / "receipt.json"))
        cargo = json.loads(self.cargo_record.read_text(encoding="utf-8"))
        self.assertEqual(cargo, {
            "directory": str(self.repo),
            "arguments": arguments,
            "toolchain": None,
            "inherited_package": None,
        })
        self.assertFalse(frame.exists())

    def test_build_uses_release_player_and_overrides_conflicting_trunk_settings(self):
        self.install_recording_children()
        for directory in (self.repo / ".agent/tmp/web-dist", self.distribution):
            with self.subTest(directory=directory):
                options = ["--output", "../site output"] if directory == self.distribution else []
                result = self.invoke(["build", *options], record_caller=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, f"Trunk stdout\n{directory}\n")
                self.assertEqual(result.stderr, "Trunk stderr\n")
                child = self.child_record()
                self.assert_application_build(child, directory)
                self.assert_package_build(child, self.demo)
                self.assertEqual((directory / "index.wasm").read_bytes(), self.demo_disk)
                self.assertIn("index.wasm", (directory / "index.js").read_text())
                self.assertIn("index.js", (directory / "machine_worker.js").read_text())
        caller = json.loads(self.caller_record.read_text(encoding="utf-8"))
        self.assertEqual(caller, {"directory": str(self.caller), "directory_unchanged": True,
                                  "environment_unchanged": True})

    def test_selected_package_rebuilds_changed_bytes_and_records_module_digest(self):
        self.install_recording_children()
        receipt = self.game.parent / "build receipt.json"
        for content in (b"first sector", b"second sector"):
            with self.subTest(content=content):
                self.disk.write_bytes(content)
                result = self.invoke(["build", "../Library outside checkout/Distinct game",
                                      "--output", self.distribution, "--receipt", receipt,
                                      "--features", "fps-benchmark"])
                self.assertEqual(result.returncode, 0, result.stderr)
                child = self.child_record()
                self.assert_application_build(child, self.distribution, features="fps-benchmark")
                self.assert_package_build(child, self.game, receipt=True)
                self.assertEqual((self.distribution / "index.wasm").read_bytes(), content)
                evidence = json.loads(receipt.read_text(encoding="utf-8"))
                self.assertEqual(evidence["disks"], [{"id": "board", "filename": "board.adf",
                                                     "sha256": sha256(content).hexdigest()}])
                self.assertEqual(evidence["module_sha256"], sha256(content).hexdigest())

    def test_engine_build_uses_explicit_config_and_example_without_packing_a_game(self):
        self.install_recording_children()
        config = self.caller / "engine config.toml"
        result = self.invoke(["build", "--engine-config", config.name, "--engine-example", "engine",
                              "--output", self.distribution])
        self.assertEqual(result.returncode, 0, result.stderr)
        child = self.child_record()
        self.assertEqual(child["arguments"][:4], ["--release", "--locked", "--no-sri", "--dist"])
        self.assertEqual(child["arguments"][5:], ["--config", str(config), "--example", "engine"])
        self.assertIsNone(child["environment"]["AMIGA_WEB_PACKAGE"])
        self.assertTrue((self.distribution / "gui_bg.wasm").is_file())
        self.assertFalse((self.distribution / "index.wasm").exists())
        self.assertFalse(self.cargo_record.exists())

    def test_concurrent_selected_builds_publish_their_own_input_and_site(self):
        self.install_recording_children()
        children = []
        with tempfile.TemporaryDirectory(prefix="concurrent sites ") as directory:
            root = Path(directory).resolve()
            for name in ("left", "right"):
                game = root / f"{name} Library" / f"{name} game"
                disk = game / "disks/board.adf"
                disk.parent.mkdir(parents=True)
                contents = f"{name} sector".encode()
                disk.write_bytes(contents)
                output = root / f"{name} site"
                command, settings = self.invocation(["build", game, "--output", output])
                settings["env"]["WEB_TEST_RECORD"] = str(root / f"{name} trunk.json")
                settings["env"]["WEB_TEST_CARGO"] = str(root / f"{name} cargo.json")
                children.append((command, settings, output, contents))

            processes = [
                self.enterContext(subprocess.Popen(command, **settings, stdout=subprocess.PIPE,
                                                   stderr=subprocess.PIPE))
                for command, settings, _, _ in children
            ]
            for process, (_, _, output, contents) in zip(processes, children):
                stdout, stderr = process.communicate(timeout=15)
                self.assertEqual(process.returncode, 0, stderr)
                self.assertTrue(stdout.endswith(f"{output}\n"))
                self.assertEqual((output / "index.wasm").read_bytes(), contents)

    def test_failed_requests_withhold_prior_site_and_preserve_build_status(self):
        self.install_recording_children()
        self.assertEqual(self.invoke(["build", "--output", self.distribution]).returncode, 0)
        cases = [
            (["serve", "missing game"], 0, 1, "Game directory does not exist", False),
            (["serve", str(self.game)], 0, 17, "board.adf", False),
            (["serve"], 43, 43, "Trunk stderr", True),
        ]
        for arguments, child_exit, expected_exit, text, trunk_started in cases:
            with self.subTest(arguments=arguments):
                result = self.invoke([*arguments, "--output", self.distribution], status=child_exit)
                self.assertEqual(result.returncode, expected_exit, result.stderr)
                self.assertNotIn(str(self.distribution), result.stdout)
                self.assertNotIn("http://", result.stdout)
                self.assertIn(text, result.stderr)
                self.assertEqual(self.trunk_record.exists(), trunk_started)
                self.assertEqual((self.distribution / "index.wasm").read_bytes(), self.demo_disk)

    def test_local_server_serves_only_the_completed_site_with_isolation_headers(self):
        self.install_recording_children()
        command, options = self.invocation(["serve", "--port", "0", "--output", self.distribution])
        with subprocess.Popen(command, **options, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL) as process:
            try:
                self.assertEqual(process.stdout.readline().strip(), "Trunk stdout")
                url = process.stdout.readline().strip()
                self.assertTrue(url.startswith("http://127.0.0.1:"), url)
                with urlopen(url + "index.wasm", timeout=5) as response:
                    self.assertEqual(response.headers["Cross-Origin-Opener-Policy"], "same-origin")
                    self.assertEqual(response.headers["Cross-Origin-Embedder-Policy"], "require-corp")
                    self.assertEqual(response.headers.get_content_type(), "application/wasm")
                    self.assertEqual(response.read(), self.demo_disk)
            finally:
                process.terminate()

    def test_docker_build_mounts_only_the_external_library_and_temporary_output(self):
        for game in (None, self.game):
            with self.subTest(game=game), patch.object(web, "run_child") as run:
                calls = []

                def docker(command, **_):
                    calls.append(command)
                    if command[1] == "buildx":
                        image_file = Path(command[command.index("--iidfile") + 1])
                        image_file.write_text("sha256:fixture", encoding="utf-8")
                    else:
                        image_command = calls[0]
                        image_file = Path(image_command[image_command.index("--iidfile") + 1])
                        site = image_file.parent / "site"
                        site.mkdir()
                        (site / "index.html").write_text("new browser Player", encoding="utf-8")

                run.side_effect = docker
                web.build_site(self.distribution, game=game, docker=True)
                image, container = calls
                self.assertEqual(image[1:9], ["buildx", "build", "--platform", "linux/amd64",
                                              "--target", "web-tools", "--load", "--iidfile"])
                self.assertEqual(image[-1], ".")
                self.assertNotIn(str(self.game.parent), " ".join(image))
                self.assertEqual(container[:4], ["docker", "run", "--rm", "--mount"])
                self.assertIn("target=/out", container[4])
                build = container[container.index("sha256:fixture") + 1:]
                expected = ["python3", "tools/web.py", "build"]
                if game:
                    self.assertIn(f"type=bind,source={game.parent},target=/library,readonly",
                                  container)
                    expected += [f"/library/{game.name}"]
                else:
                    self.assertNotIn("target=/library", " ".join(container))
                self.assertEqual(build, [*expected, "--output", "/out/site"])
                self.assertTrue((self.distribution / "index.html").is_file())

    def test_docker_serve_prints_the_url_for_the_port_passed_to_compose(self):
        for port_args, environment, port in (([], {}, 8080),
                                             ([], {"TRUNK_SERVE_PORT": "8142"}, 8142),
                                             (["--port", "8123"], {"TRUNK_SERVE_PORT": "8142"}, 8123)):
            output = StringIO()
            with self.subTest(port=port), patch.dict(os.environ, environment, clear=True), \
                 patch.object(web, "build_site") as build, patch.object(web, "run_child") as run, \
                 redirect_stdout(output):
                def check_launch(command, *, env):
                    build.assert_called_once()
                    self.assertEqual(command, ["docker", "compose", "-f", "tools/docker/compose.yaml",
                                               "up", "web"])
                    self.assertEqual(env["AMIGA_WEB_PORT"], str(port))
                    self.assertEqual(env["AMIGA_WEB_DIR"], str(self.distribution))
                    self.assertEqual(output.getvalue(), f"http://127.0.0.1:{port}/\n")
                    raise web.ChildFailed(38)

                run.side_effect = check_launch
                status = web.main(["serve", "--docker", "--output", str(self.distribution), *port_args])
                self.assertEqual(status, 38)
                run.assert_called_once()

    def test_usage_missing_child_and_interrupt(self):
        result = self.invoke([])
        self.assertEqual(result.returncode, 0)
        self.assertIn("usage: python tools/web.py", result.stdout)
        for arguments in (["invalid"], ["build", "first", "second"]):
            result = self.invoke(arguments)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertFalse(self.trunk_record.exists())
        result = self.invoke(["build", "--output", self.distribution], record_caller=True)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("Could not start the browser package builder:", result.stderr)
        self.install_recording_children()
        (self.bin_dir / ("trunk.exe" if os.name == "nt" else "trunk")).unlink()
        result = self.invoke(["build", "--output", self.distribution], record_caller=True)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("Could not start Trunk:", result.stderr)
        with patch.object(web, "run_child", side_effect=KeyboardInterrupt):
            self.assertEqual(web.main(["build", "--output", str(self.distribution)]), 130)
        self.assertFalse(self.distribution.exists())

    def test_failed_docker_container_does_not_publish_or_start_compose(self):
        self.distribution.mkdir()
        (self.distribution / web.OUTPUT_MARKER).touch()
        earlier = self.distribution / "index.html"
        earlier.write_text("completed earlier build", encoding="utf-8")
        calls = []

        def docker(command, **_):
            calls.append(command[1])
            if command[1] == "buildx":
                id_file = Path(command[command.index("--iidfile") + 1])
                id_file.write_text("sha256:fixture", encoding="utf-8")
            elif command[1] == "run":
                raise web.ChildFailed(37)

        with patch.object(web, "run_child", side_effect=docker):
            status = web.main(["serve", str(self.game), "--docker", "--output", str(self.distribution)])
        self.assertEqual(status, 37)
        self.assertEqual(calls, ["buildx", "run"])
        self.assertEqual(earlier.read_text(encoding="utf-8"), "completed earlier build")


if __name__ == "__main__":
    unittest.main()

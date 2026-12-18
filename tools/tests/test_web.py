"""Exercise the browser launcher and its child process contracts."""

from contextlib import redirect_stderr, redirect_stdout
import errno
from hashlib import sha256
from io import BytesIO, StringIO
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
from zipfile import ZipFile


TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import web

LAUNCHER = TOOLS / "web.py"
DEMO_LIBRARY = Path("tests/browser_demo/library")
DEMO_DISK = Path("Disk Patrol/disks/Disk Patrol Board.adf")
WASM_HEADER = b"\x00asm\x01\x00\x00\x00"
FRAME_HEADER = b"AMIGAGAME\x01"
TEST_ROM = b"test ROM"
FINGERPRINT_SETTINGS = {
    "CARGO_UNSTABLE_CHECKSUM_FRESHNESS": "true",
    "CARGO_BUILD_FINGERPRINT": "content",
    "RUSTC_WRAPPER": "",
    "RUSTC_WORKSPACE_WRAPPER": "",
}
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
    "CARGO_PROFILE_RELEASE_LTO": "thin",
    "CARGO_PROFILE_RELEASE_OPT_LEVEL": "1",
    "TRUNK_CONFIG": "unrelated.toml",
    "TRUNK_BUILD_EXAMPLE": "unrelated_worker",
    "TRUNK_BUILD_FEATURES": "unrelated-feature",
    "TRUNK_BUILD_DIST": "unrelated output",
    "TRUNK_BUILD_FILEHASH": "true",
    "AMIGA_WEB_PACKAGE": "a different Library game",
}
RECORD_TRUNK = dedent("""\
    from hashlib import sha256
    import json
    import os
    from pathlib import Path
    import sys

    arguments = sys.argv[1:]
    names = os.environ["WEB_TEST_KEYS"].split()
    environment = {name: os.environ.get(name) for name in names}
    invocation = {
        "directory": str(Path.cwd().resolve()),
        "arguments": arguments,
        "environment": environment,
    }
    if "--message-format=json-render-diagnostics" in arguments:
        target = Path(os.environ["CARGO_TARGET_DIR"])
        target.mkdir(parents=True, exist_ok=True)
        artifact = target / "gui.wasm"
        source = Path("crates/gui/src/main.rs").read_bytes()
        opt_level = os.environ["WEB_TEST_OPT_LEVEL"]
        identity = sha256(source + str(arguments).encode() + opt_level.encode()).digest()
        module = b"\\x00asm\\x01\\x00\\x00\\x00\\x00\\x22\\x01s" + identity
        fresh = artifact.is_file() and artifact.read_bytes() == module
        if not fresh:
            pending = target / f"{os.getpid()}.wasm"
            pending.write_bytes(module)
            pending.replace(artifact)
        Path(os.environ["WEB_TEST_COMPILE"]).write_text(json.dumps(invocation), encoding="utf-8")
        print(json.dumps({
            "reason": "compiler-artifact",
            "target": {"name": "gui", "kind": ["bin"]},
            "executable": str(artifact),
            "profile": {"opt_level": opt_level},
            "fresh": fresh,
        }))
        sys.exit(0)

    Path(os.environ["WEB_TEST_RECORD"]).write_text(json.dumps(invocation), encoding="utf-8")
    print("Trunk stdout")
    print("Trunk stderr", file=sys.stderr)
    status = int(os.environ["WEB_TEST_EXIT"])
    if status:
        sys.exit(status)

    output = Path(arguments[arguments.index("--dist") + 1])
    output.mkdir()
    if "--example" in arguments:
        data = b"engine wasm"
    else:
        data = (Path(os.environ["CARGO_TARGET_DIR"]) / "gui.wasm").read_bytes()
        data += b"\\x00\\x03\\x01to"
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
    import time

    arguments = sys.argv[1:]
    Path(os.environ["WEB_TEST_CARGO"]).write_text(json.dumps({
        "directory": str(Path.cwd().resolve()),
        "arguments": arguments,
        "toolchain": os.environ.get("RUSTUP_TOOLCHAIN"),
        "inherited_package": os.environ.get("AMIGA_WEB_PACKAGE"),
    }), encoding="utf-8")
    game, frame, *receipt = map(Path, arguments[arguments.index("--") + 1:])
    if barrier_directory := os.environ.get("WEB_TEST_PACKAGE_BARRIER"):
        barrier = Path(barrier_directory)
        (barrier / (game.name + ".ready")).touch()
        deadline = time.monotonic() + 10
        while len(list(barrier.glob("*.ready"))) < 2:
            if time.monotonic() >= deadline:
                raise RuntimeError("Both game validations must be able to run together.")
            time.sleep(0.01)
    assets = sorted(game.glob("disks/*.adf"))
    if not assets:
        print("Disk board (board.adf) is invalid: board.adf is missing", file=sys.stderr)
        sys.exit(17)
    contents = [asset.read_bytes() for asset in assets]
    kickstart = game / "kick.rom"
    rom = kickstart.read_bytes() if kickstart.is_file() else b"test ROM"
    disks = [{"id": asset.stem, "filename": asset.name} for asset in assets]
    manifest = {"id": game.name, "disks": disks, "mounted": [disks[0]["id"], None, None, None]}
    segments = [json.dumps(manifest).encode(), rom, *contents]
    frame.write_bytes(b"AMIGAGAME\\x01" + b"".join(len(segment).to_bytes(4, "little") + segment
                                               for segment in segments))
    if receipt:
        receipt[0].write_text(json.dumps({
            "game_id": game.name,
            "rom_sha256": sha256(rom).hexdigest(),
            "disks": [{**disk, "sha256": sha256(data).hexdigest()}
                      for disk, data in zip(disks, contents)],
        }), encoding="utf-8")
""")
RECORDED_COMPILER = "rustc 1.100.0-nightly (fixture)"
RECORD_RUSTC = dedent(f"""\
    import os
    import sys

    assert sys.argv[1:] == ["-vV"]
    assert os.environ["RUSTUP_TOOLCHAIN"] == "nightly"
    print({RECORDED_COMPILER!r})
    print("host: synthetic-host")
    print("LLVM version: 23.0.0")
""")
RECORD_CALLER = dedent("""\
    import json
    import os
    from pathlib import Path
    import runpy
    import subprocess
    import sys

    launcher, record, *arguments = sys.argv[1:]
    sys.argv = [launcher, *arguments]
    sys.path.insert(0, str(Path(launcher).parent))
    original_run = subprocess.run

    def run(command, **options):
        if command[0] == "rustc":
            compiler = Path(launcher).parents[1] / "fixture_rustc.py"
            command = [sys.executable, str(compiler), *command[1:]]
        return original_run(command, **options)

    subprocess.run = run

    directory = Path.cwd().resolve()
    environment = dict(os.environ)
    try:
        runpy.run_path(launcher, run_name="__main__")
    finally:
        if record:
            Path(record).write_text(json.dumps({
                "directory": str(directory),
                "directory_unchanged": Path.cwd().resolve() == directory,
                "environment_unchanged": os.environ == environment,
            }), encoding="utf-8")
""")


def read_wasm_length(stream):
    value = 0
    for shift in range(0, 35, 7):
        byte = stream.read(1)[0]
        value |= (byte & 127) << shift
        if byte < 128:
            return value
    raise AssertionError("Invalid fixture Wasm section length")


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
        self.compile_record = root / "compile.json"
        self.base_root = self.repo / ".agent/tmp/application-builds/browser"
        self.caller_record = root / "caller.json"
        self.distribution = root / "site output"
        self.game = root / "Library outside checkout/Distinct game"
        self.disk = self.game / "disks/board.adf"
        self.demo = self.repo / DEMO_LIBRARY / "Disk Patrol"
        self.source = self.repo / "crates/gui/src/main.rs"
        for path in (self.launcher.parent, self.caller, self.bin_dir, self.disk.parent, self.source.parent):
            path.mkdir(parents=True)
        shutil.copyfile(LAUNCHER, self.launcher)
        shutil.copyfile(TOOLS / "application_build_lock.py", self.launcher.with_name("application_build_lock.py"))
        shutil.copytree(TOOLS.parent / DEMO_LIBRARY, self.repo / DEMO_LIBRARY)
        self.demo_disk = (TOOLS.parent / DEMO_LIBRARY / DEMO_DISK).read_bytes()
        self.source.write_bytes(b"fixture source one")
        for name in ("Cargo.lock", "Trunk.toml", "crates/gui/index.html",
                     "crates/gui/main.js", "crates/gui/machine_worker.js"):
            (self.repo / name).write_text(name, encoding="utf-8")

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
        (self.repo / "fixture_rustc.py").write_text(RECORD_RUSTC, encoding="utf-8")

    def invocation(self, arguments, *, status=0, record_caller=False, opt_level="3"):
        keys = {*CALLER_SETTINGS, *EXPECTED_SETTINGS, "WEB_TEST_SENTINEL", "CARGO_TARGET_DIR",
                "CARGO_BUILD_BUILD_DIR", *FINGERPRINT_SETTINGS}
        env = {name: value for name, value in os.environ.items() if name not in keys}
        env.update(
            PATH=str(self.bin_dir),
            WEB_TEST_KEYS=" ".join(sorted(keys)),
            WEB_TEST_RECORD=str(self.trunk_record),
            WEB_TEST_CARGO=str(self.cargo_record),
            WEB_TEST_COMPILE=str(self.compile_record),
            WEB_TEST_EXIT=str(status),
            WEB_TEST_OPT_LEVEL=opt_level,
            WEB_TEST_SENTINEL="caller value",
            **CALLER_SETTINGS,
        )
        self.trunk_record.unlink(missing_ok=True)
        self.cargo_record.unlink(missing_ok=True)
        self.compile_record.unlink(missing_ok=True)
        record = str(self.caller_record) if record_caller else ""
        command = [sys.executable, "-c", RECORD_CALLER, str(self.launcher), record, *map(str, arguments)]
        return command, {"cwd": self.caller, "env": env, "text": True, "encoding": "utf-8"}

    def invoke(self, arguments, **options):
        command, settings = self.invocation(arguments, **options)
        return subprocess.run(command, **settings, capture_output=True, timeout=15)

    def child_record(self):
        return json.loads(self.trunk_record.read_text(encoding="utf-8"))

    def assert_application_build(self, child, destination, *, features=None, lto="off"):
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
        self.assertEqual(environment["CARGO_PROFILE_RELEASE_LTO"], lto)
        self.assertEqual(environment["CARGO_PROFILE_RELEASE_OPT_LEVEL"], "3")
        applicable_settings = EXPECTED_SETTINGS.keys() | {
            "CARGO_PROFILE_RELEASE_LTO", "CARGO_PROFILE_RELEASE_OPT_LEVEL",
        }
        for setting in CALLER_SETTINGS.keys() - applicable_settings:
            self.assertIsNone(environment[setting])
        self.assertEqual(environment["WEB_TEST_SENTINEL"], "caller value")
        self.assert_compile_inputs(environment, features)

    def assert_compile_inputs(self, environment, features):
        variant = self.base_root / (features or "ordinary")
        self.assertEqual(environment["CARGO_TARGET_DIR"], str(variant / "cargo"))
        self.assertEqual(environment["CARGO_BUILD_BUILD_DIR"], str(self.base_root / "cargo-intermediates"))
        for name, value in FINGERPRINT_SETTINGS.items():
            self.assertEqual(environment[name], value)
        self.assertIsNone(environment["AMIGA_WEB_PACKAGE"])

    def assert_player_compile(self, *, features=None):
        child = json.loads(self.compile_record.read_text(encoding="utf-8"))
        self.assertEqual(child["directory"], str(self.repo))
        arguments = ["--release", "--locked", "--target", "wasm32-unknown-unknown", "--manifest-path",
                     str(self.repo / "crates/gui/Cargo.toml"), "--bin", "gui",
                     "--message-format=json-render-diagnostics"]
        if features:
            arguments += ["--features", features]
        self.assertEqual(child["arguments"], arguments)
        self.assert_compile_inputs(child["environment"], features)

    def assert_build_record(self, site, *, module="index.wasm", lto="off", features=(), opt_level="3"):
        record = json.loads((site / ".amiga-web-build").read_text(encoding="utf-8"))
        digest = sha256((site / module).read_bytes()).hexdigest()
        provenance = {"base", "game"}
        self.assertEqual({key: value for key, value in record.items() if key not in provenance}, {
            "profile": "release",
            "opt_level": opt_level,
            "lto": lto,
            "pgo": {
                "mode": "off",
                "profile_sha256": None,
                "settings": {
                    "compiler": f"{RECORDED_COMPILER}\nLLVM version: 23.0.0",
                    "target": "wasm32-unknown-unknown",
                    "rustflags": EXPECTED_SETTINGS["RUSTFLAGS"],
                    "build_std": EXPECTED_SETTINGS["CARGO_UNSTABLE_BUILD_STD"],
                },
            },
            "features": list(features),
            "local_overrides": True,
            "wasm": {module: digest},
        })
        if module == "index.wasm":
            self.assertLessEqual(provenance, record.keys())
            self.assertEqual(set(record["base"]), {
                "key", "cargo_fingerprint", "cargo_module_sha256", "module_sha256",
            })
        else:
            self.assertTrue(provenance.isdisjoint(record))
        return record

    def assert_run_receipt(self, receipt, record):
        contents = json.loads(receipt.read_text(encoding="utf-8"))
        preparation = contents.pop("preparation")
        self.assertEqual(contents, record["game"])
        base = preparation["base"]
        packaging = preparation["packaging"]
        for duration in (base["cargo_seconds"], base["site_seconds"],
                         packaging["validation_seconds"], packaging["embedding_seconds"]):
            self.assertIsInstance(duration, (int, float))
            self.assertGreaterEqual(duration, 0)
        return base["reuse"], base["cargo_fresh"]

    def assert_package_build(self, game):
        cargo = json.loads(self.cargo_record.read_text(encoding="utf-8"))
        frame = Path(cargo["arguments"][-2])
        self.assertEqual(frame.name, "game.frame")
        arguments = ["--locked", "--quiet", "-p", "gui", "--bin", "browser-package",
                     "--", str(game), str(frame), str(frame.with_name("receipt.json"))]
        self.assertEqual(cargo, {
            "directory": str(self.repo),
            "arguments": arguments,
            "toolchain": None,
            "inherited_package": None,
        })
        self.assertFalse(frame.exists())

    def assert_package_contents(self, contents, record, game, disks, *, rom=TEST_ROM):
        stream = BytesIO(contents)
        self.assertEqual(stream.read(8), WASM_HEADER)
        game_sections = []
        while kind := stream.read(1):
            start = stream.tell() - 1
            payload = BytesIO(stream.read(read_wasm_length(stream)))
            if kind == b"\x00" and payload.read(read_wasm_length(payload)) == b"amiga-game":
                game_sections.append((start, payload.read()))
        self.assertEqual(len(game_sections), 1)
        start, frame = game_sections[0]
        self.assertEqual(stream.tell(), len(contents))
        self.assertEqual(record["base"]["module_sha256"], sha256(contents[:start]).hexdigest())
        self.assertEqual(record["game"]["frame_sha256"], sha256(frame).hexdigest())
        self.assertEqual(record["game"]["module_sha256"], sha256(contents).hexdigest())
        self.assertEqual(record["game"]["base_module_sha256"], record["base"]["module_sha256"])
        frame_stream = BytesIO(frame)
        self.assertEqual(frame_stream.read(len(FRAME_HEADER)), FRAME_HEADER)

        def segment():
            return frame_stream.read(int.from_bytes(frame_stream.read(4), "little"))

        manifest = json.loads(segment())
        self.assertEqual(manifest["id"], game)
        self.assertEqual(record["game"]["game_id"], game)
        self.assertEqual(manifest["mounted"], [Path(disks[0][0]).stem, None, None, None])
        self.assertEqual(segment(), rom)
        self.assertEqual(record["game"]["rom_sha256"], sha256(rom).hexdigest())
        identifiers = [{"id": Path(name).stem, "filename": name} for name, _ in disks]
        self.assertEqual(manifest["disks"], identifiers)
        for _, expected in disks:
            self.assertEqual(segment(), expected)
        self.assertEqual(frame_stream.read(), b"")
        self.assertEqual(record["game"]["disks"],
                         [{**disk, "sha256": sha256(data).hexdigest()}
                          for disk, (_, data) in zip(identifiers, disks)])

    def test_build_uses_release_player_and_overrides_conflicting_trunk_settings(self):
        self.install_recording_children()
        distributions = []
        for directory in (self.repo / ".agent/tmp/web-dist", self.distribution):
            with self.subTest(directory=directory):
                options = ["--output", "../site output"] if directory == self.distribution else []
                result = self.invoke(["build", *options], record_caller=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                if options:
                    self.assertEqual(result.stdout, f"{directory}\n")
                    self.assertEqual(result.stderr, "Browser base hit (Cargo fresh).\n")
                    self.assertFalse(self.trunk_record.exists())
                else:
                    self.assertEqual(result.stdout, f"Trunk stdout\n{directory}\n")
                    self.assertEqual(result.stderr, "Trunk stderr\nBrowser base miss (Cargo built).\n")
                    self.assert_application_build(self.child_record(), directory)
                self.assert_player_compile()
                self.assert_package_build(self.demo)
                self.assertIn("index.wasm", (directory / "index.js").read_text())
                self.assertIn("index.js", (directory / "machine_worker.js").read_text())
                record = self.assert_build_record(directory)
                self.assert_package_contents((directory / "index.wasm").read_bytes(), record,
                                             self.demo.name, [(DEMO_DISK.name, self.demo_disk)])
                distributions.append({
                    path.relative_to(directory): sha256(path.read_bytes()).hexdigest()
                    for path in directory.rglob("*") if path.is_file()
                })
        self.assertIn(Path(".amiga-web-build"), distributions[0])
        self.assertEqual(distributions[0], distributions[1])
        caller = json.loads(self.caller_record.read_text(encoding="utf-8"))
        self.assertEqual(caller, {"directory": str(self.caller), "directory_unchanged": True,
                                  "environment_unchanged": True})

    def test_selected_packages_reuse_game_free_base_and_record_served_module(self):
        self.install_recording_children()
        receipt = self.game.parent / "build receipt.json"
        first_receipt = self.repo / ".agent/tmp/first receipt.json"
        demo_site = self.repo / ".agent/tmp/first site"
        features = "fps-benchmark"
        result = self.invoke(["build", self.demo, "--output", demo_site, "--features", features,
                              "--receipt", first_receipt])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_application_build(self.child_record(), demo_site, features=features)
        self.assert_player_compile(features=features)
        self.assert_package_build(self.demo)
        first = self.assert_build_record(demo_site, features=(features,))
        self.assertEqual(self.assert_run_receipt(first_receipt, first), ("miss", False))
        self.assert_package_contents((demo_site / "index.wasm").read_bytes(), first, self.demo.name,
                                     [(DEMO_DISK.name, self.demo_disk)])

        rom = b"distinct fixture kickstart"
        (self.game / "kick.rom").write_bytes(rom)
        additional_disk = self.disk.with_name("next.adf")
        additional_disk.write_bytes(b"second disk")
        previous = first
        for content in (b"first sector", b"edited sector"):
            self.disk.write_bytes(content)
            result = self.invoke(["build", "../Library outside checkout/Distinct game",
                                  "--output", self.distribution, "--receipt", receipt, "--features", features])
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse(self.trunk_record.exists())
            self.assert_player_compile(features=features)
            self.assert_package_build(self.game)
            record = self.assert_build_record(self.distribution, features=(features,))
            self.assertEqual(self.assert_run_receipt(receipt, record), ("hit", True))
            for key in ("key", "cargo_module_sha256", "module_sha256"):
                self.assertEqual(record["base"][key], first["base"][key])
            self.assertNotEqual(record["wasm"], previous["wasm"])
            self.assert_package_contents((self.distribution / "index.wasm").read_bytes(), record, self.game.name,
                                         [(self.disk.name, content), (additional_disk.name, b"second disk")], rom=rom)
            previous = record

        archive = self.base_root / features / (first["base"]["key"] + ".zip")
        with ZipFile(archive) as base:
            wasm = base.read("index.wasm")
            self.assertEqual(sha256(wasm).hexdigest(), first["base"]["module_sha256"])
            self.assertNotIn(b"amiga-game", wasm)
            self.assertFalse(any(name.endswith(".frame") for name in base.namelist()))

    def test_rebuilds_missing_or_corrupt_base_and_changed_source(self):
        self.install_recording_children()
        arguments = ["build", "--output", self.distribution]
        result = self.invoke(arguments)
        self.assertEqual(result.returncode, 0, result.stderr)
        first = self.assert_build_record(self.distribution)
        archive = self.base_root / "ordinary" / (first["base"]["key"] + ".zip")
        archive.unlink()
        result = self.invoke(arguments)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.trunk_record.exists())
        recovered = self.assert_build_record(self.distribution)
        self.assertIn("Browser base miss (Cargo fresh).", result.stderr)
        self.assertEqual(recovered, first)

        with ZipFile(archive) as base:
            files = {name: base.read(name) for name in base.namelist()}
        files["main.js"] = b"changed while stored"
        with ZipFile(archive, "w") as base:
            for name, data in files.items():
                base.writestr(name, data)
        result = self.invoke(arguments)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.trunk_record.exists())
        recovered = self.assert_build_record(self.distribution)
        self.assertIn("Browser base miss (Cargo fresh).", result.stderr)
        self.assertEqual(recovered, first)
        self.assertNotEqual((self.distribution / "main.js").read_bytes(), files["main.js"])

        modified = self.source.stat()
        self.source.write_bytes(b"fixture source two")
        os.utime(self.source, ns=(modified.st_atime_ns, modified.st_mtime_ns))
        result = self.invoke(arguments)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.trunk_record.exists())
        changed = self.assert_build_record(self.distribution)
        self.assertIn("Browser base miss (Cargo built).", result.stderr)
        self.assertNotEqual(changed["base"]["cargo_module_sha256"], first["base"]["cargo_module_sha256"])
        self.assertNotEqual(changed["wasm"], first["wasm"])

        result = self.invoke(arguments, opt_level="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.trunk_record.exists())
        settings = self.assert_build_record(self.distribution, opt_level="1")
        self.assertIn("Browser base miss (Cargo built).", result.stderr)
        self.assertNotEqual(settings["base"]["key"], changed["base"]["key"])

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
        self.assertEqual(child["environment"]["CARGO_PROFILE_RELEASE_LTO"], "off")
        self.assertEqual(child["environment"]["CARGO_PROFILE_RELEASE_OPT_LEVEL"], "3")
        self.assertTrue((self.distribution / "gui_bg.wasm").is_file())
        self.assertFalse((self.distribution / "index.wasm").exists())
        self.assertFalse(self.cargo_record.exists())
        self.assertFalse(self.compile_record.exists())
        self.assert_build_record(self.distribution, module="gui_bg.wasm")

    def test_observation_build_uses_ordinary_release_with_player_observers(self):
        self.install_recording_children()
        features = "browser-test-observation"
        result = self.invoke(["build", "--output", self.distribution, "--features", features])
        self.assertEqual(result.returncode, 0, result.stderr)
        child = self.child_record()
        self.assert_application_build(child, self.distribution, features=features)
        self.assert_player_compile(features=features)
        self.assert_package_build(self.demo)
        self.assert_build_record(self.distribution, features=(features,))

    def test_concurrent_selected_builds_publish_their_own_input_and_site(self):
        self.install_recording_children()
        children = []
        records = []
        runs = []
        with tempfile.TemporaryDirectory(prefix="concurrent sites ") as directory:
            root = Path(directory).resolve()
            for name in ("left", "right"):
                game = root / f"{name} Library" / f"{name} game"
                disk = game / "disks/board.adf"
                disk.parent.mkdir(parents=True)
                contents = f"{name} sector".encode()
                disk.write_bytes(contents)
                output = root / f"{name} site"
                receipt = root / f"{name} receipt.json"
                command, settings = self.invocation(["build", game, "--output", output, "--receipt", receipt])
                settings["env"]["WEB_TEST_RECORD"] = str(root / f"{name} trunk.json")
                settings["env"]["WEB_TEST_CARGO"] = str(root / f"{name} cargo.json")
                settings["env"]["WEB_TEST_COMPILE"] = str(root / f"{name} compile.json")
                settings["env"]["WEB_TEST_PACKAGE_BARRIER"] = str(root)
                children.append((command, settings, output, game.name, contents, receipt))

            processes = [
                self.enterContext(subprocess.Popen(command, **settings, stdout=subprocess.PIPE,
                                                   stderr=subprocess.PIPE))
                for command, settings, _, _, _, _ in children
            ]
            for process, (_, _, output, game, contents, receipt) in zip(processes, children):
                stdout, stderr = process.communicate(timeout=15)
                self.assertEqual(process.returncode, 0, stderr)
                self.assertTrue(stdout.endswith(f"{output}\n"))
                record = self.assert_build_record(output)
                records.append(record)
                runs.append(self.assert_run_receipt(receipt, record))
                self.assert_package_contents((output / "index.wasm").read_bytes(), record, game,
                                             [("board.adf", contents)])
            self.assertEqual(len(list(root.glob("* trunk.json"))), 1)
            self.assertEqual(len(list(root.glob("* compile.json"))), 2)

        self.assertCountEqual(runs, [("miss", False), ("hit", True)])
        self.assertEqual(records[0]["base"]["key"], records[1]["base"]["key"])
        self.assertEqual(records[0]["base"]["module_sha256"], records[1]["base"]["module_sha256"])
        self.assertNotEqual(records[0]["wasm"], records[1]["wasm"])

    def test_failed_requests_withhold_prior_site_and_preserve_build_status(self):
        self.install_recording_children()
        self.assertEqual(self.invoke(["build", "--output", self.distribution]).returncode, 0)
        build_record = (self.distribution / ".amiga-web-build").read_bytes()
        module = (self.distribution / "index.wasm").read_bytes()
        cases = [
            (["serve", "missing game"], 0, 1, "Game directory does not exist", False),
            (["serve", str(self.game)], 0, 17, "board.adf", False),
            (["serve", "--final"], 43, 43, "Trunk stderr", True),
        ]
        for arguments, child_exit, expected_exit, text, trunk_started in cases:
            with self.subTest(arguments=arguments):
                result = self.invoke([*arguments, "--output", self.distribution], status=child_exit)
                self.assertEqual(result.returncode, expected_exit, result.stderr)
                self.assertNotIn(str(self.distribution), result.stdout)
                self.assertNotIn("http://", result.stdout)
                self.assertIn(text, result.stderr)
                self.assertEqual(self.trunk_record.exists(), trunk_started)
                self.assertEqual((self.distribution / "index.wasm").read_bytes(), module)
                self.assertEqual((self.distribution / ".amiga-web-build").read_bytes(), build_record)

    def test_local_server_serves_the_completed_final_site_with_isolation_headers(self):
        self.install_recording_children()
        contents = b"selected game disk"
        self.disk.write_bytes(contents)
        command, options = self.invocation([
            "serve", "../Library outside checkout/Distinct game", "--port", "0",
            "--output", "../site output", "--final",
        ])
        with subprocess.Popen(command, **options, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL) as process:
            try:
                self.assertEqual(process.stdout.readline().strip(), "Trunk stdout")
                url = process.stdout.readline().strip()
                self.assertTrue(url.startswith("http://127.0.0.1:"), url)
                child = self.child_record()
                self.assert_application_build(child, self.distribution, features="final", lto="fat")
                self.assert_player_compile(features="final")
                self.assert_package_build(self.game)
                record = self.assert_build_record(self.distribution, lto="fat", features=("final",))
                with urlopen(url + "index.wasm", timeout=5) as response:
                    self.assertEqual(response.headers["Cross-Origin-Opener-Policy"], "same-origin")
                    self.assertEqual(response.headers["Cross-Origin-Embedder-Policy"], "require-corp")
                    self.assertEqual(response.headers.get_content_type(), "application/wasm")
                    served = response.read()
                    self.assertEqual(sha256(served).hexdigest(), record["wasm"]["index.wasm"])
                    self.assert_package_contents(served, record, self.game.name, [("board.adf", contents)])
            finally:
                process.terminate()

    def test_usage_missing_child_and_interrupt(self):
        result = self.invoke([])
        self.assertEqual(result.returncode, 0)
        self.assertIn("usage: python tools/web.py", result.stdout)
        for arguments in (["invalid"], ["build", "first", "second"], ["build", "--features", "final"]):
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


if __name__ == "__main__":
    unittest.main()

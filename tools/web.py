"""Build and serve a self-contained Amiga 500 Player."""

import argparse
import errno
from functools import partial
from hashlib import sha256
from http import HTTPStatus
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUTPUT = REPO_ROOT / ".agent/tmp/web-dist"
DEFAULT_GAME = REPO_ROOT / "tests/browser_demo/library/Disk Patrol"
PACKAGE_INTERMEDIATES = REPO_ROOT / ".agent/tmp/web-package-intermediates"
PRODUCTION_HTML = REPO_ROOT / "crates/gui/index.html"
PRODUCTION_CONFIG = REPO_ROOT / "Trunk.toml"
PACKED_INPUT = "AMIGA_WEB_PACKAGE"
OUTPUT_MARKER = ".amiga-web-build"
WASM_TARGET = "wasm32-unknown-unknown"
WEB_ENVIRONMENT = {
    "RUSTUP_TOOLCHAIN": "nightly",
    "CARGO_UNSTABLE_BUILD_STD": "std,panic_abort",
    "CARGO_BUILD_WARNINGS": "deny",
    "NO_COLOR": "true",
    "RUSTFLAGS": (
        "-C target-feature=+atomics,+bulk-memory,+mutable-globals "
        "-C link-arg=--shared-memory -C link-arg=--max-memory=4294967296 "
        "-C link-arg=--import-memory -C link-arg=--export=__wasm_init_tls "
        "-C link-arg=--export=__tls_size -C link-arg=--export=__tls_align "
        "-C link-arg=--export=__tls_base"
    ),
}


class ChildFailed(Exception):
    def __init__(self, status):
        self.status = status if status >= 0 else 128 - status


def run_child(command, *, env=None):
    status = subprocess.run(command, cwd=REPO_ROOT, env=env).returncode
    if status:
        raise ChildFailed(status)


def local_web_build_overrides(environment):
    variables = {
        "CARGO_BUILD_TARGET", "CARGO_BUILD_RUSTC", "CARGO_BUILD_RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS", "RUSTC",
        "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_LINKER",
        "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS",
    }
    return any(key in variables or key.startswith("CARGO_PROFILE_RELEASE_")
               for key in map(str.upper, environment))


def trunk_build(destination, *, features=None, engine=None, frame=None, lto="off"):
    environment = {
        key: value for key, value in os.environ.items()
        if not key.startswith("TRUNK_BUILD_")
        and key not in ("TRUNK_CONFIG", "CARGO_ENCODED_RUSTFLAGS", PACKED_INPUT)
    }
    environment.update(WEB_ENVIRONMENT)
    environment.update(CARGO_PROFILE_RELEASE_LTO=lto, CARGO_PROFILE_RELEASE_OPT_LEVEL="3")
    command = ["trunk", "build", "--release", "--locked", "--no-sri", "--dist", str(destination)]
    if engine:
        config, example = engine
        command += ["--config", str(config), "--example", example]
    else:
        command += ["--config", str(PRODUCTION_CONFIG)]
        if features:
            command += ["--features", features]
        command += [str(PRODUCTION_HTML)]
    if frame:
        # Give every invocation its own final Cargo artifact and Trunk site. A
        # dedicated local cache reuses dependencies without storing game data
        # in the ordinary Cargo target or an inherited compiler cache.
        environment.update({
            PACKED_INPUT: str(frame),
            "CARGO_TARGET_DIR": str(frame.parent / "target"),
            "CARGO_BUILD_BUILD_DIR": str(PACKAGE_INTERMEDIATES),
            "RUSTC_WRAPPER": "",
            "RUSTC_WORKSPACE_WRAPPER": "",
        })
    try:
        run_child(command, env=environment)
    except OSError as error:
        raise OSError(f"Could not start Trunk: {error}") from error
    try:
        compiler_output = subprocess.run(
            ["rustc", "-vV"], cwd=REPO_ROOT, env=environment, text=True, stdout=subprocess.PIPE,
        )
    except OSError as error:
        raise OSError(f"Could not identify the Browser compiler: {error}") from error
    if compiler_output.returncode:
        raise ChildFailed(compiler_output.returncode)
    compiler = "\n".join(line for line in compiler_output.stdout.splitlines()
                         if not line.startswith("host:")).strip()
    return {
        "profile": "release",
        "opt_level": environment["CARGO_PROFILE_RELEASE_OPT_LEVEL"],
        "lto": lto,
        "pgo": {
            "mode": "off",
            "profile_sha256": None,
            "settings": {
                "compiler": compiler,
                "target": WASM_TARGET,
                "rustflags": WEB_ENVIRONMENT["RUSTFLAGS"],
                "build_std": WEB_ENVIRONMENT["CARGO_UNSTABLE_BUILD_STD"],
            },
        },
        "features": features.split(",") if features else [],
        "local_overrides": local_web_build_overrides(os.environ),
    }


def prepare_game(game, frame, receipt):
    environment = {
        key: value for key, value in os.environ.items()
        if key not in (*WEB_ENVIRONMENT, "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET", PACKED_INPUT)
    }
    command = ["cargo", "run", "--locked", "--quiet", "-p", "gui", "--bin", "browser-package",
               "--", str(game), str(frame)]
    if receipt is not None:
        command.append(str(receipt))
    try:
        run_child(command, env=environment)
    except OSError as error:
        raise OSError(f"Could not start the browser package builder: {error}") from error


def normalize_site(site):
    (site / "gui.js").rename(site / "index.js")
    (site / "gui_bg.wasm").rename(site / "index.wasm")
    names = (("gui.js", "index.js"), ("gui_bg.wasm", "index.wasm"))
    for entry in site.iterdir():
        if entry.is_file() and entry.suffix in (".html", ".js"):
            original = entry.read_text(encoding="utf-8")
            source = original
            for old, new in names:
                source = source.replace(old, new)
            if source != original:
                entry.write_text(source, encoding="utf-8")


def owned_output(path):
    if not path.exists():
        return
    if not path.is_dir() or (any(path.iterdir()) and not (path / OUTPUT_MARKER).is_file()
                              and not (path == DEFAULT_OUTPUT and (path / "gui_bg.wasm").is_file())):
        raise ValueError(f"Choose an empty output directory or an earlier Amiga browser build: {path}")


def publish_site(site, destination):
    owned_output(destination)
    previous = site.parent / "previous"
    if destination.exists():
        destination.rename(previous)
    try:
        site.rename(destination)
    except OSError:
        if previous.exists():
            previous.rename(destination)
        raise


def allow_local_output(path):
    if not path.is_relative_to(REPO_ROOT):
        return
    relative = path.relative_to(REPO_ROOT).as_posix()
    if relative == ".agent/tmp" or relative.startswith(".agent/tmp/"):
        return
    result = subprocess.run(["git", "check-ignore", "--quiet", "--", relative], cwd=REPO_ROOT,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if result.returncode:
        raise ValueError("Put a selected game's output outside the checkout or in a Git-ignored directory.")


def build_site(destination, *, game=None, features=None, engine=None, receipt=None):
    if game is not None:
        if not game.is_dir():
            raise ValueError(f"Game directory does not exist: {game}")
        allow_local_output(destination)
        if receipt is not None:
            allow_local_output(receipt)
    owned_output(destination)
    if receipt is not None and receipt.is_relative_to(destination):
        raise ValueError("Choose a build receipt path outside the site directory.")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f".{destination.name}-", dir=destination.parent) as stage:
        scratch = Path(stage)
        site = scratch / "site"
        package_receipt = scratch / "receipt.json" if receipt else None
        if engine is not None:
            settings = trunk_build(site, engine=engine)
        else:
            frame = scratch / "game.frame"
            prepare_game(game if game is not None else DEFAULT_GAME, frame, package_receipt)
            lto = "fat" if features == "final" else "off"
            settings = trunk_build(site, features=features, frame=frame, lto=lto)
            normalize_site(site)
        if not (site / "index.html").is_file():
            raise ValueError("The browser build did not produce index.html.")
        modules = wasm_digests(site)
        if not modules:
            raise ValueError("The browser build did not produce a Wasm module.")
        settings["wasm"] = modules
        (site / OUTPUT_MARKER).write_text(json.dumps(settings, indent=2) + "\n", encoding="utf-8")
        document = None
        if package_receipt is not None:
            document = json.loads(package_receipt.read_text(encoding="utf-8"))
            document["module_sha256"] = modules["index.wasm"]
        publish_site(site, destination)
        if document is not None:
            receipt.parent.mkdir(parents=True, exist_ok=True)
            receipt.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")


def sha256_stream(stream):
    digest = sha256()
    for block in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(block)
    return digest.hexdigest()


def wasm_digests(site):
    digests = {}
    for path in sorted(site.glob("*.wasm")):
        with path.open("rb") as module:
            digests[path.name] = sha256_stream(module)
    return digests


def site_build_identity(site):
    settings = json.loads((site / OUTPUT_MARKER).read_text(encoding="utf-8"))
    if not isinstance(settings, dict) or not settings.get("wasm") or settings["wasm"] != wasm_digests(site):
        raise ValueError("The browser Wasm files do not match their build record.")
    return settings


class IsolatedFiles(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm"}

    def send_head(self):
        if self.path == "/favicon.ico" and not Path(self.translate_path(self.path)).is_file():
            self.send_response(HTTPStatus.NO_CONTENT)
            self.end_headers()
            return None
        return super().send_head()

    def end_headers(self):
        self.send_header("Cross-Origin-Opener-Policy", "same-origin")
        self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        super().end_headers()


def serve_site(directory, port):
    handler = partial(IsolatedFiles, directory=directory)
    host = "127.0.0.1"
    try:
        server = ThreadingHTTPServer((host, port), handler)
    except OSError as error:
        if getattr(error, "winerror", None) in (10013, 10048) or error.errno == errno.EADDRINUSE:
            alternate_port = 8082 if port == 8081 else 8081
            raise OSError(
                f"{error}\n"
                f"Could not start the local browser server on {host}:{port}. "
                f"Try another port with `python tools/app.py browser run --port {alternate_port}`. "
                "Keep any game directory and `--output` arguments from your original command."
            ) from error
        raise
    with server:
        print(f"http://{host}:{server.server_port}/", flush=True)
        server.serve_forever()


def add_package_arguments(parser):
    parser.add_argument("game", metavar="GAME_DIR", nargs="?", type=Path,
                        help="native Library game directory (default: Disk Patrol)")
    parser.add_argument("--output", type=Path, help="directory for the completed site")


def main(arguments):
    parser = argparse.ArgumentParser(prog="python tools/web.py", description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    build = actions.add_parser("build", help="compile a static browser package")
    serve = actions.add_parser("serve", help="build and serve a browser package on loopback")
    for action in (build, serve):
        add_package_arguments(action)
        mode = action.add_mutually_exclusive_group()
        mode.add_argument("--final", action="store_true",
                          help="use FatLTO and omit the Chip RAM DMA transfer check")
        mode.add_argument("--features", choices=("browser-test-observation", "fps-benchmark"),
                          help=argparse.SUPPRESS)
    build.add_argument("--receipt", type=Path, help=argparse.SUPPRESS)
    build.add_argument("--engine-config", type=Path, help=argparse.SUPPRESS)
    build.add_argument("--engine-example", help=argparse.SUPPRESS)
    serve.add_argument("--port", type=int, help="loopback port (default: 8080)")
    if not arguments:
        parser.print_help()
        return 0
    options = parser.parse_args(arguments)
    features = "final" if options.final else options.features
    engine_config = getattr(options, "engine_config", None)
    engine_example = getattr(options, "engine_example", None)
    receipt = getattr(options, "receipt", None)
    if bool(engine_config) != bool(engine_example) or (
        engine_config and (options.game or features or receipt)
    ):
        parser.error("An engine build takes both engine options and its own output directory.")
    if receipt and options.game is None:
        parser.error("A build receipt requires a Library game directory.")
    engine = (engine_config.resolve(), engine_example) if engine_config else None
    if engine and options.output is None:
        parser.error("An engine build needs an explicit output directory.")
    destination = (options.output or DEFAULT_OUTPUT).resolve()
    game = options.game.resolve() if options.game else None
    try:
        port = getattr(options, "port", None)
        if options.action == "serve" and port is None:
            port = int(os.environ.get("TRUNK_SERVE_PORT", "8080"))
        if options.action == "serve" and not 0 <= port <= 65535:
            raise ValueError("Choose a server port between 0 and 65535.")
        build_site(destination, game=game, features=features, engine=engine,
                   receipt=receipt.resolve() if receipt else None)
        if options.action == "serve":
            serve_site(destination, port)
        else:
            print(destination)
    except ChildFailed as error:
        return error.status
    except KeyboardInterrupt:
        return 130
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

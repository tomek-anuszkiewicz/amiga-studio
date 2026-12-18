"""Build and serve a self-contained Amiga 500 Player."""

import argparse
import errno
from functools import partial
from hashlib import sha256
from http import HTTPStatus
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from time import perf_counter
from zipfile import BadZipFile, ZipFile

if __package__:
    from .application_build_lock import application_build_lock
else:
    from application_build_lock import application_build_lock


REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUTPUT = REPO_ROOT / ".agent/tmp/web-dist"
DEFAULT_GAME = REPO_ROOT / "tests/browser_demo/library/Disk Patrol"
BUILD_ROOT = REPO_ROOT / ".agent/tmp/application-builds/browser"
PRODUCTION_HTML = REPO_ROOT / "crates/gui/index.html"
PRODUCTION_CONFIG = REPO_ROOT / "Trunk.toml"
OUTPUT_MARKER = ".amiga-web-build"
BASE_MANIFEST = ".amiga-web-base"
WASM_TARGET = "wasm32-unknown-unknown"
GAME_SECTION = b"amiga-game"
LEGACY_PACKAGE_INPUT = "AMIGA_WEB_PACKAGE"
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


def build_environment(lto):
    environment = {
        key: value for key, value in os.environ.items()
        if not key.startswith("TRUNK_BUILD_")
        and key not in ("TRUNK_CONFIG", "CARGO_ENCODED_RUSTFLAGS", LEGACY_PACKAGE_INPUT)
    }
    environment.update(WEB_ENVIRONMENT)
    environment.update(CARGO_PROFILE_RELEASE_LTO=lto, CARGO_PROFILE_RELEASE_OPT_LEVEL="3")
    return environment


def trunk_build(destination, environment, *, features=None, engine=None):
    command = ["trunk", "build", "--release", "--locked", "--no-sri", "--dist", str(destination)]
    if engine:
        config, example = engine
        command += ["--config", str(config), "--example", example]
    else:
        command += ["--config", str(PRODUCTION_CONFIG)]
        if features:
            command += ["--features", features]
        command += [str(PRODUCTION_HTML)]
    try:
        run_child(command, env=environment)
    except OSError as error:
        raise OSError(f"Could not start Trunk: {error}") from error


def build_settings(environment, features, lto):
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
        if key not in (*WEB_ENVIRONMENT, "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET", LEGACY_PACKAGE_INPUT)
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


def cargo_module(environment, features):
    # Cargo checks the effective inputs before returning the executable. Its
    # artifact message distinguishes a fresh result from an actual compile.
    command = ["cargo", "build", "--release", "--locked", "--target", WASM_TARGET,
               "--manifest-path", str(PRODUCTION_HTML.with_name("Cargo.toml")),
               "--bin", "gui", "--message-format=json-render-diagnostics"]
    if features:
        command += ["--features", features]
    result = subprocess.run(command, cwd=REPO_ROOT, env=environment, text=True, stdout=subprocess.PIPE)
    if result.returncode:
        raise ChildFailed(result.returncode)
    for line in result.stdout.splitlines():
        record = json.loads(line)
        target = record.get("target", {})
        if record.get("reason") == "compiler-artifact" and target.get("name") == "gui" and "bin" in target["kind"]:
            module = Path(record["executable"])
            return module, file_digest(module), record["fresh"], record["profile"]["opt_level"]
    raise ValueError("Cargo did not identify the compiled Browser Player.")


def base_key(settings, raw_digest, environment):
    # These are the files the production Trunk recipe reads outside Cargo.
    recipe = [REPO_ROOT / "Cargo.lock", PRODUCTION_CONFIG, PRODUCTION_HTML, PRODUCTION_HTML.with_name("main.js"),
              PRODUCTION_HTML.with_name("machine_worker.js"), Path(__file__).resolve()]
    tools = {}
    for name in ("trunk", "wasm-bindgen", "wasm-opt"):
        path = shutil.which(name, path=environment.get("PATH"))
        tools[name] = file_digest(Path(path)) if path else None
    inputs = {
        "settings": settings,
        "cargo_module": raw_digest,
        "recipe": {path.name: file_digest(path) for path in recipe},
        "tools": tools,
        "tool_options": {key: value for key, value in environment.items()
                         if key.startswith(("TRUNK_", "BINARYEN_")) and not key.startswith("TRUNK_SERVE_")},
    }
    return sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()


def restore_base(archive_path, site, key):
    try:
        with ZipFile(BytesIO(archive_path.read_bytes())) as archive:
            record = json.loads(archive.read(BASE_MANIFEST))
            if not isinstance(record, dict) or record.get("key") != key:
                return False
            manifest = record.get("files")
            names = archive.namelist()
            if (not isinstance(manifest, dict) or set(names) != {BASE_MANIFEST, *manifest}
                    or len(names) != len(manifest) + 1 or not {"index.html", "index.wasm"} <= manifest.keys()):
                return False
            for name, digest in manifest.items():
                with archive.open(name) as contents:
                    if sha256_stream(contents) != digest:
                        return False
            archive.extractall(site, manifest)
    except (FileNotFoundError, BadZipFile, KeyError, ValueError):
        return False
    return True


def save_base(site, archive_path, key):
    paths = sorted(path for path in site.rglob("*") if path.is_file())
    with tempfile.TemporaryDirectory(prefix=".base-", dir=archive_path.parent) as scratch:
        pending = Path(scratch) / archive_path.name
        with ZipFile(pending, "w") as archive:
            manifest = {}
            for path in paths:
                name = path.relative_to(site).as_posix()
                manifest[name] = file_digest(path)
                archive.write(path, name)
            archive.writestr(BASE_MANIFEST, json.dumps({"key": key, "files": manifest}))
        pending.replace(archive_path)


def player_base(site, features, lto):
    variant = BUILD_ROOT / (features or "ordinary")
    variant.mkdir(parents=True, exist_ok=True)
    environment = build_environment(lto)
    environment.update({
        "CARGO_TARGET_DIR": str(variant / "cargo"),
        "CARGO_BUILD_BUILD_DIR": str(BUILD_ROOT / "cargo-intermediates"),
        "CARGO_UNSTABLE_CHECKSUM_FRESHNESS": "true",
        "CARGO_BUILD_FINGERPRINT": "content",
        "RUSTC_WRAPPER": "",
        "RUSTC_WORKSPACE_WRAPPER": "",
    })
    settings = build_settings(environment, features, lto)
    # Cargo refreshes one executable path per variant. Keep it stable while
    # hashing and assembling the base, then package the game in the caller's site.
    with application_build_lock(variant / "build.lock"):
        started = perf_counter()
        module, raw_digest, fresh, settings["opt_level"] = cargo_module(environment, features)
        cargo_seconds = perf_counter() - started
        key = base_key(settings, raw_digest, environment)
        archive_path = variant / (key + ".zip")
        started = perf_counter()
        reused = restore_base(archive_path, site, key)
        if not reused:
            trunk_build(site, environment, features=features)
            normalize_site(site)
            if file_digest(module) != raw_digest or base_key(settings, raw_digest, environment) != key:
                raise ValueError("Browser build inputs changed while assembling the Player. Run the build again.")
            if not (site / "index.html").is_file() or not (site / "index.wasm").is_file():
                raise ValueError("The Browser Player base did not produce index.html and index.wasm.")
            save_base(site, archive_path, key)
        site_seconds = perf_counter() - started
    settings["base"] = {
        "key": key,
        "cargo_fingerprint": environment["CARGO_BUILD_FINGERPRINT"],
        "cargo_module_sha256": raw_digest,
        "module_sha256": file_digest(site / "index.wasm"),
    }
    preparation = {
        "reuse": "hit" if reused else "miss",
        "cargo_fresh": fresh,
        "cargo_seconds": cargo_seconds,
        "site_seconds": site_seconds,
    }
    print(f"Browser base {'hit' if reused else 'miss'} (Cargo {'fresh' if fresh else 'built'}).",
          file=sys.stderr)
    return settings, preparation


def wasm_length(value):
    if not 0 <= value <= 0xFFFFFFFF:
        raise ValueError("The browser game is too large for a Wasm section.")
    data = bytearray()
    while value >= 128:
        data.append((value & 127) | 128)
        value >>= 7
    data.append(value)
    return data


def embed_game(module, frame):
    name = wasm_length(len(GAME_SECTION)) + GAME_SECTION
    with module.open("r+b") as output, frame.open("rb") as source:
        if output.read(8) != b"\x00asm\x01\x00\x00\x00":
            raise ValueError("The Browser Player is not a WebAssembly version 1 module.")
        output.seek(0, os.SEEK_END)
        output.write(b"\x00" + wasm_length(len(name) + frame.stat().st_size) + name)
        shutil.copyfileobj(source, output)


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
        document = None
        if engine is not None:
            environment = build_environment("off")
            trunk_build(site, environment, engine=engine)
            settings = build_settings(environment, None, "off")
        else:
            frame = scratch / "game.frame"
            package_receipt = scratch / "receipt.json"
            started = perf_counter()
            prepare_game(game if game is not None else DEFAULT_GAME, frame, package_receipt)
            validation_seconds = perf_counter() - started
            lto = "fat" if features == "final" else "off"
            settings, base_preparation = player_base(site, features, lto)
            started = perf_counter()
            embed_game(site / "index.wasm", frame)
            packaging = {"validation_seconds": validation_seconds,
                         "embedding_seconds": perf_counter() - started}
            document = json.loads(package_receipt.read_text(encoding="utf-8"))
            document["frame_sha256"] = file_digest(frame)
            document["base_module_sha256"] = settings["base"]["module_sha256"]
            document["module_sha256"] = file_digest(site / "index.wasm")
            settings["game"] = document
        if not (site / "index.html").is_file():
            raise ValueError("The browser build did not produce index.html.")
        modules = wasm_digests(site)
        if not modules:
            raise ValueError("The browser build did not produce a Wasm module.")
        settings["wasm"] = modules
        (site / OUTPUT_MARKER).write_text(json.dumps(settings, indent=2) + "\n", encoding="utf-8")
        publish_site(site, destination)
        if receipt is not None and document is not None:
            receipt.parent.mkdir(parents=True, exist_ok=True)
            receipt_document = {**document, "preparation": {"base": base_preparation, "packaging": packaging}}
            receipt.write_text(json.dumps(receipt_document, indent=2) + "\n", encoding="utf-8")


def sha256_stream(stream):
    digest = sha256()
    for block in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(block)
    return digest.hexdigest()


def file_digest(path):
    with path.open("rb") as stream:
        return sha256_stream(stream)


def wasm_digests(site):
    return {path.name: file_digest(path) for path in sorted(site.glob("*.wasm"))}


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

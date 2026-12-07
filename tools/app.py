"""Build and run the native Studio or the browser Player."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tomllib

from web import REPO_ROOT


NATIVE_BINARY = "amiga-studio"
WEB_LAUNCHER = REPO_ROOT / "tools/web.py"


def exit_status(returncode):
    return returncode if returncode >= 0 else 128 - returncode


def build_native(profile):
    command = [
        "cargo", "build", "-p", "gui", "--bin", NATIVE_BINARY,
        "--profile", profile, "--message-format=json-render-diagnostics",
    ]
    result = subprocess.run(
        command, cwd=REPO_ROOT, stdout=subprocess.PIPE, encoding="utf-8", errors="replace",
    )
    if result.returncode:
        return exit_status(result.returncode), None

    for line in result.stdout.splitlines():
        if not line.startswith("{"):
            continue
        message = json.loads(line)
        if message.get("reason") == "compiler-artifact" and message.get("executable"):
            target = message["target"]
            if target["name"] == NATIVE_BINARY and "bin" in target["kind"]:
                return 0, (REPO_ROOT / message["executable"]).resolve()
    raise ValueError(f"Cargo did not report the {NATIVE_BINARY} executable.")


def native(action, profile, launch_arguments):
    status, executable = build_native(profile)
    if status:
        return status
    if action == "build":
        print(executable)
        return 0
    return exit_status(subprocess.run([str(executable), *launch_arguments], cwd=REPO_ROOT).returncode)


def browser_distribution():
    config = (REPO_ROOT / os.environ.get("TRUNK_CONFIG", "Trunk.toml")).resolve()
    directory = config if config.is_dir() else config.parent
    distribution = os.environ.get("TRUNK_BUILD_DIST")
    if distribution is None:
        if config.is_dir():
            config /= "Trunk.toml"
        with config.open("rb") as stream:
            distribution = tomllib.load(stream).get("build", {}).get("dist", "dist")
    return (directory / distribution).resolve()


def browser(action):
    distribution = browser_distribution() if action == "build" else None
    # Trunk serve keeps its watcher and can start even when its initial build fails.
    # Require a successful standalone build before starting the server.
    command = [sys.executable, str(WEB_LAUNCHER)]
    status = exit_status(subprocess.run([*command, "build"], cwd=REPO_ROOT).returncode)
    if status:
        return status
    if action == "build":
        print(distribution)
        return 0

    # Let Trunk report the bound address, including port, TLS and base path overrides.
    log = os.environ.get("RUST_LOG", "warn")
    env = {**os.environ, "RUST_LOG": f"{log},trunk::serve=info"}
    return exit_status(subprocess.run([*command, "serve"], cwd=REPO_ROOT, env=env).returncode)


def main(arguments):
    parser = argparse.ArgumentParser(
        prog="python tools/app.py", description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=(
            "Commands\n"
            "  native build   Build the native Studio.\n"
            "  native run     Build and launch the native Studio.\n"
            "  browser build  Build the browser Player.\n"
            "  browser run    Build and serve the browser Player.\n"
            "\n"
            "Pass native launch arguments after --.\n"
            "Browser options use Trunk's environment variables."
        ),
    )
    platforms = parser.add_subparsers(dest="platform", required=True)
    for platform in ("native", "browser"):
        commands = platforms.add_parser(platform).add_subparsers(dest="action", required=True)
        for action in ("build", "run"):
            command = commands.add_parser(action)
            if platform == "native":
                command.add_argument("--profile", default="release", help="Cargo profile (default: release)")
    if not arguments:
        parser.print_help()
        return 0

    launch_arguments = []
    if "--" in arguments:
        separator = arguments.index("--")
        arguments, launch_arguments = arguments[:separator], arguments[separator + 1:]
    options = parser.parse_args(arguments)
    if launch_arguments and (options.platform, options.action) != ("native", "run"):
        parser.error("Only native run accepts arguments after --.")

    try:
        if options.platform == "native":
            return native(options.action, options.profile, launch_arguments)
        return browser(options.action)
    except KeyboardInterrupt:
        return 130
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

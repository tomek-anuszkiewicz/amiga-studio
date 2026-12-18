"""Build and run the native Studio or the browser Player."""

import argparse
import os
import subprocess
import sys
from threading import Thread

from web import REPO_ROOT, add_package_arguments

sys.path.insert(0, str(REPO_ROOT))
from tools.native_release import build_native


WEB_LAUNCHER = REPO_ROOT / "tools/web.py"


def exit_status(returncode):
    return returncode if returncode >= 0 else 128 - returncode


def forward_output(source, destination):
    with source:
        for line in source:
            destination.write(line)
            destination.flush()


def native(options, launch_arguments):
    features = ("native-app-tests",) if options.test_support else ()
    executable = build_native(REPO_ROOT, profile=options.profile, features=features, final=options.final)
    if options.action == "build":
        print(executable)
        return 0
    command = [str(executable), *launch_arguments]
    if os.name != "nt":
        return exit_status(subprocess.run(command, cwd=REPO_ROOT).returncode)

    # Windows GUI executables need explicit pipes for output to the calling console.
    with subprocess.Popen(command, cwd=REPO_ROOT, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, encoding="utf-8", errors="replace") as process:
        stdout = Thread(target=forward_output, args=(process.stdout, sys.stdout))
        stdout.start()
        try:
            forward_output(process.stderr, sys.stderr)
        except KeyboardInterrupt:
            process.terminate()
            raise
        finally:
            stdout.join()
        return exit_status(process.wait())


def browser(options):
    action = "serve" if options.action == "run" else "build"
    command = [sys.executable, str(WEB_LAUNCHER), action]
    if options.game:
        command.append(str(options.game.resolve()))
    if options.output:
        command.extend(("--output", str(options.output.resolve())))
    if options.action == "run" and options.port is not None:
        command.extend(("--port", str(options.port)))
    if options.final:
        command.append("--final")
    return exit_status(subprocess.run(command, cwd=REPO_ROOT).returncode)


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
            "Browser commands take a Library game directory or build the project demo."
        ),
    )
    platforms = parser.add_subparsers(dest="platform", required=True)
    for platform in ("native", "browser"):
        commands = platforms.add_parser(platform).add_subparsers(dest="action", required=True)
        for action in ("build", "run"):
            command = commands.add_parser(action)
            optimization = "FatLTO and fresh PGO" if platform == "native" else "FatLTO"
            command.add_argument("--final", action="store_true",
                                 help=f"use {optimization} and omit the Chip RAM DMA transfer check")
            if platform == "native":
                command.add_argument("--profile", default="release", help="Cargo profile (default: release)")
                command.add_argument("--test-support", action="store_true",
                                     help="include the Native end-to-end test controls")
            else:
                add_package_arguments(command)
                if action == "run":
                    command.add_argument("--port", type=int, help="loopback port (default: 8080)")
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
            return native(options, launch_arguments)
        return browser(options)
    except KeyboardInterrupt:
        return 130
    except subprocess.CalledProcessError as error:
        return exit_status(error.returncode)
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

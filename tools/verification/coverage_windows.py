"""Run instrumented Nextest binaries and export their LLVM coverage on Windows."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

from case_report import CONTEXT
from repository import REPO_ROOT, workspace_packages


SCRIPT = "tools/verification/coverage_windows.py"
INPUTS_ENV = "AMIGA_VERIFY_COVERAGE_INPUTS"
TARGET = ".agent/tmp/coverage-target"
NEXTEST_CONFIG = ["--config-file", ".config/nextest.toml"]
NEXTEST_RUN = [*NEXTEST_CONFIG, "--profile", "default", "--retries", "0", "--no-tests", "fail"]
IGNORE_FILENAME = r"[/\\]test_runner[/\\]"
ENV_ASSIGNMENT = re.compile(r'\$env:([A-Za-z_][A-Za-z_0-9]*)="((?:`u\{[0-9a-f]+\})*)"')


def coverage_environment(root, inputs):
    target = str(root / TARGET)
    build = {**os.environ, "CARGO_TARGET_DIR": target, "CARGO_BUILD_BUILD_DIR": target,
             "CARGO_LLVM_COV_TARGET_DIR": target, "CARGO_LLVM_COV_BUILD_DIR": target,
             "CARGO_INCREMENTAL": "0"}
    setup = subprocess.run(["cargo", "llvm-cov", "show-env", "--pwsh"], cwd=root, env=build,
                           stdout=subprocess.PIPE, encoding="utf-8", check=True)
    settings = {}
    # Decode cargo-llvm-cov's Unicode-escaped assignments without evaluating shell code.
    for line in setup.stdout.splitlines():
        match = ENV_ASSIGNMENT.fullmatch(line)
        if not match:
            raise ValueError(f"Invalid cargo llvm-cov show-env assignment: {line.partition('=')[0]}")
        name, value = match.groups()
        settings[name] = "".join(chr(int(code, 16)) for code in re.findall(r"`u\{([0-9a-f]+)\}", value))
    if settings.get("CARGO_LLVM_COV") != "1" or not settings.get("RUSTC_WRAPPER"):
        raise ValueError("cargo llvm-cov did not configure coverage instrumentation")
    return {**build, **settings, "LLVM_PROFILE_FILE": str(inputs / "%p-%m.profraw")}


def run_tests(root, inputs, selection):
    environment = coverage_environment(root, inputs)
    inventory = inputs / "binaries.json"
    with inventory.open("xb") as output:
        subprocess.run(["cargo", "nextest", "list", "--list-type", "binaries-only", "--message-format", "json",
                        *NEXTEST_CONFIG, *selection], cwd=root, env=environment, stdout=output, check=True)
    command = ["cargo", "nextest", "run", "--binaries-metadata", str(inventory), "--no-fail-fast", *NEXTEST_RUN]
    if environment.get(CONTEXT["parent_invocation_id"]):
        command = [sys.executable, str(Path(__file__).with_name("run_rust_tests.py")), "--", *command]
    return subprocess.run(command, cwd=root, env=environment).returncode


def coverage_objects(inventory, target, workspace_ids):
    build = inventory["rust-build-meta"]
    artifact_dir = Path(build["target-directory"]).resolve()
    build_dir = Path(build.get("build-directory", artifact_dir)).resolve()
    if artifact_dir != target or build_dir != target:
        raise ValueError("Nextest inventory identifies an unexpected Cargo build directory")
    binaries = inventory["rust-binaries"]
    if not binaries:
        raise ValueError("Nextest inventory contains no test binaries")
    paths = {Path(binary["binary-path"]) for binary in binaries.values()}
    for package, artifacts in build["non-test-binaries"].items():
        if package in workspace_ids:
            paths.update(target / artifact["path"] for artifact in artifacts
                         if Path(artifact["path"]).suffix.lower() in {".exe", ".dll"})
    objects = {path.resolve() for path in paths}
    if any(not path.is_relative_to(target) or not path.is_file() for path in objects):
        raise ValueError("Nextest inventory contains a missing object or one outside the coverage target")
    return sorted(objects)


def llvm_tools(build):
    overrides = [os.environ.get(name) for name in ("LLVM_PROFDATA", "LLVM_COV")]
    if all(overrides):
        return overrides
    libdir = build["platforms"]["host"]["libdir"]
    if libdir["status"] != "available":
        raise ValueError("Nextest inventory is missing the Rust host toolchain library directory")
    bin_dir = Path(libdir["path"]).parent / "bin"
    return [override or str(bin_dir / (tool + ".exe"))
            for override, tool in zip(overrides, ("llvm-profdata", "llvm-cov"))]


def run_llvm(command, root, *, stdout=None):
    result = subprocess.run(command, cwd=root, stdout=stdout, stderr=subprocess.PIPE, encoding="utf-8",
                            errors="replace")
    if result.stderr:
        print(result.stderr, file=sys.stderr, end="", flush=True)
    if result.returncode or result.stderr.strip():
        # LLVM can exit zero with mismatched coverage mappings and incomplete data.
        raise ValueError(f"{Path(command[0]).name} {command[1]} did not complete without diagnostics")


def coverage_filter(root):
    separator = r"[/\\]"
    workspace = separator.join(re.sub(r"([.^$*+?{}\[\]|()])", r"\\\1", part)
                               for part in root.as_posix().split("/"))
    prefix = f"^{workspace}{separator}(.+{separator})?"
    return (f"{IGNORE_FILENAME}|{prefix}(tests|examples|benches){separator}|"
            rf"{prefix}(tests\.rs|[0-9a-zA-Z_-]+[_-]tests\.rs)$")


def export(root, inputs):
    inventory = json.loads((inputs / "binaries.json").read_text(encoding="utf-8"))
    packages, _ = workspace_packages(root)
    objects = coverage_objects(inventory, (root / TARGET).resolve(), {package["id"] for package in packages})
    profdata, cov = llvm_tools(inventory["rust-build-meta"])

    raw_profiles = sorted(inputs.glob("*.profraw"))
    if not raw_profiles:
        raise ValueError("The current Nextest invocation produced no raw coverage profiles")
    profiles = inputs / "profiles.txt"
    merged = inputs / "coverage.profdata"
    profiles.write_text("".join(f"{path}\n" for path in raw_profiles), encoding="utf-8")
    run_llvm([profdata, "merge", "-sparse", "-f", str(profiles), "-o", str(merged)], root)

    response = inputs / "objects.rsp"
    # Forward slashes and quoting keep spaces and Windows path separators literal in LLVM's argument file.
    response.write_text("".join(f'-object "{path.as_posix()}"\n' for path in objects), encoding="utf-8")
    report = root / ".agent/tmp/coverage/coverage.json"
    pending = inputs / "coverage.json"
    with pending.open("xb") as output:
        run_llvm([cov, "export", "-format=text", f"-instr-profile={merged}", f"@{response}",
                  "-ignore-filename-regex", coverage_filter(root)], root, stdout=output)
    pending.replace(report)
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("test", "export"))
    scope = parser.add_mutually_exclusive_group()
    scope.add_argument("-p", dest="package")
    scope.add_argument("--workspace", action="store_true")
    parser.add_argument("--exclude", choices=("test_runner",))
    args = parser.parse_args(argv)
    if args.operation == "test" and not (args.package and args.exclude is None or args.workspace and args.exclude):
        parser.error("Select a package or the workspace with test_runner excluded")
    try:
        inputs = Path(os.environ[INPUTS_ENV])
        if args.operation == "export":
            return export(REPO_ROOT, inputs)
        selection = ["-p", args.package] if args.package else ["--workspace", "--exclude", args.exclude]
        return run_tests(REPO_ROOT, inputs, selection)
    except KeyboardInterrupt:
        return 130
    except (OSError, subprocess.CalledProcessError, KeyError, TypeError, ValueError) as error:
        print(f"[ERROR] Windows coverage {args.operation} failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())

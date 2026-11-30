"""Run instrumented Nextest binaries and export their LLVM coverage."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile

from case_report import CONTEXT
from coverage_attribution import attribute_profiles, quote_response_path
from coverage_merge import merge_reports
from repository import REPO_ROOT, workspace_packages


SCRIPT = "tools/verification/coverage_run.py"
TARGET = ".agent/tmp/coverage-target"
SCOPE = "scope.json"
RAW_REPORT = "coverage-export.json"
NEXTEST_CONFIG = ["--config-file", ".config/nextest.toml"]
NEXTEST_RUN = [*NEXTEST_CONFIG, "--profile", "default", "--retries", "0", "--no-tests", "fail"]
ENV_ASSIGNMENT = re.compile(r'\$env:([A-Za-z_][A-Za-z_0-9]*)="((?:`u\{[0-9a-f]+\})*)"')
SHARED_LIBRARY_SUFFIXES = {".dll", ".so", ".dylib"}


def coverage_environment(root):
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
    return {**build, **settings}


def write_input(path, content):
    with path.open("x", encoding="utf-8", newline="\n") as output:
        output.write(content)


def interrupted(returncode):
    # Windows reports Ctrl+C as STATUS_CONTROL_C_EXIT when the child exits directly.
    return returncode in (130, -signal.SIGINT) or returncode & 0xFFFFFFFF == 0xC000013A


def collect_inventory(root, inputs, selection, environment):
    # Nextest forwards Cargo's artifact records before its own JSON and leaves rendered diagnostics on stderr.
    command = ["cargo", "nextest", "list", "--list-type", "binaries-only", "--message-format", "json",
               "--cargo-message-format", "json-render-diagnostics", *NEXTEST_CONFIG, *selection]
    result = subprocess.run(command, cwd=root, env=environment, stdout=subprocess.PIPE, encoding="utf-8")
    inventory = None
    with (inputs / "cargo-build.jsonl").open("x", encoding="utf-8", newline="\n") as build_log:
        for line in result.stdout.split("\n"):
            if not line.strip():
                continue
            item = json.loads(line)
            if isinstance(item, dict) and "reason" in item:
                build_log.write(line + "\n")
            elif (inventory is None and isinstance(item, dict)
                  and {"rust-build-meta", "rust-binaries"} <= item.keys()):
                inventory = item
            else:
                raise ValueError("Unexpected JSON in Nextest's binary inventory output")
    result.check_returncode()
    if inventory is None:
        raise ValueError("Nextest did not return a binary inventory")
    write_input(inputs / "binaries.json", json.dumps(inventory) + "\n")
    return inventory


def target_triple(build):
    platforms = build["platforms"]
    platform = platforms["targets"][0] if platforms["targets"] else platforms["host"]
    return platform["platform"]["triple"]


def build_target(build, target):
    artifact_dir = Path(build["target-directory"]).resolve()
    build_dir = Path(build.get("build-directory", artifact_dir)).resolve()
    if artifact_dir != target or build_dir != target:
        raise ValueError("Nextest inventory identifies an unexpected Cargo build directory")
    return artifact_dir


def windows_profile_path(path):
    name = str(path)
    return name.isascii() and "%" not in name


def windows_profile_stage(environment):
    # The profiling runtime reads its path through the narrow C environment
    # and interprets percent signs as substitutions. Use a fresh compatible
    # directory when the checkout's absolute path cannot be passed literally.
    for candidate in (environment.get("TMP"), environment.get("TEMP"), tempfile.gettempdir()):
        if not candidate:
            continue
        try:
            directory = Path(candidate).resolve()
            if windows_profile_path(directory):
                return Path(tempfile.mkdtemp(prefix="amiga-coverage-", dir=directory))
        except OSError:
            continue
    raise ValueError("Set TMP or TEMP to a writable directory with an ASCII path and no percent signs "
                     "to collect coverage from this checkout")


def run_nextest(command, root, inputs, environment):
    directory = inputs
    if sys.platform == "win32" and not windows_profile_path(inputs):
        directory = windows_profile_stage(environment)
        print(f"[INFO] Windows raw profile staging directory: {directory}", flush=True)
    # An absolute path reaches the tests and children that change working directory.
    # It is supplied only at execution time, so it cannot affect Cargo fingerprints.
    execution = {**environment, "LLVM_PROFILE_FILE": str(directory / "%p-%m.profraw")}
    code = subprocess.run(command, cwd=root, env=execution).returncode
    if interrupted(code):
        # Processes may still hold or write profiles. The log identifies their directory.
        return 130
    if directory != inputs:
        try:
            for profile in directory.glob("*.profraw"):
                destination = inputs / profile.name
                if destination.exists():
                    raise FileExistsError(f"Raw profile already exists: {destination}")
                shutil.move(profile, destination)
            directory.rmdir()
        except OSError as error:
            raise ValueError(f"Nextest exited with code {code}. Could not transfer all raw profiles "
                             f"from {directory} to {inputs}: {error}") from error
    return code


def run_tests(root, inputs, selection):
    packages, _ = workspace_packages(root)
    full_workspace = selection[0] == "--workspace"
    ordinary = {package["name"] for package in packages} - {"test_runner"}
    names = sorted(ordinary if full_workspace else {selection[1]})
    if not names or set(names) - ordinary:
        raise ValueError("Coverage selection contains unknown ordinary packages")
    environment = coverage_environment(root)
    inventory = collect_inventory(root, inputs, selection, environment)
    build = inventory["rust-build-meta"]
    target = build_target(build, (root / TARGET).resolve())
    scope = {"test_packages": names, "full_workspace": full_workspace,
             "build_target": str(target), "target_triple": target_triple(build),
             "source_files": "current production source in selected ordinary packages"}
    write_input(inputs / SCOPE, json.dumps(scope, indent=2) + "\n")

    command = ["cargo", "nextest", "run", "--binaries-metadata", str(inputs / "binaries.json"),
               "--no-fail-fast", *NEXTEST_RUN]
    if environment.get(CONTEXT["parent_invocation_id"]):
        command = [sys.executable, str(Path(__file__).with_name("run_rust_tests.py")), "--", *command]
    return run_nextest(command, root, inputs, environment)


def coverage_objects(inventory, target, workspace_ids, selected_ids):
    build = inventory["rust-build-meta"]
    build_target(build, target)
    binaries = inventory["rust-binaries"]
    if not binaries:
        raise ValueError("Nextest inventory contains no test binaries")
    if any(binary["package-id"] not in selected_ids for binary in binaries.values()):
        raise ValueError("Nextest inventory contains tests outside the selected packages")
    paths = {Path(binary["binary-path"]) for binary in binaries.values()}
    for package, artifacts in build["non-test-binaries"].items():
        if package not in workspace_ids:
            continue
        for artifact in artifacts:
            path = target / artifact["path"]
            if artifact["kind"] == "bin-exe" and package in selected_ids:
                paths.add(path)
            elif artifact["kind"] == "dylib" and path.suffix.lower() in SHARED_LIBRARY_SUFFIXES:
                # Cargo also lists import libraries and symbols alongside some dynamic libraries.
                paths.add(path)
    objects = sorted({path.resolve() for path in paths})
    for path in objects:
        if not path.is_relative_to(target) or not path.is_file():
            raise ValueError(f"Nextest inventory contains a missing object or one outside the coverage target: {path}")
    return objects


def llvm_tools(build):
    overrides = [os.environ.get(name) for name in ("LLVM_PROFDATA", "LLVM_COV")]
    if all(overrides):
        return overrides
    return [override or llvm_tool(build, tool)
            for override, tool in zip(overrides, ("llvm-profdata", "llvm-cov"))]


def llvm_tool(build, tool):
    libdir = build["platforms"]["host"]["libdir"]
    if libdir["status"] != "available":
        raise ValueError("Nextest inventory is missing the Rust host toolchain library directory")
    bin_dir = Path(libdir["path"]).parent / "bin"
    suffix = ".exe" if sys.platform == "win32" else ""
    return str(bin_dir / (tool + suffix))


def run_llvm(command, root, diagnostics, *, stdout=None):
    result = subprocess.run(command, cwd=root, stdout=stdout, stderr=subprocess.PIPE, encoding="utf-8",
                            errors="replace")
    if result.stderr:
        print(result.stderr, file=sys.stderr, end="", flush=True)
    write_input(diagnostics, result.stderr)
    if interrupted(result.returncode):
        raise KeyboardInterrupt
    if result.returncode or result.stderr.strip():
        # LLVM can exit zero with mismatched coverage mappings and incomplete data.
        raise ValueError(f"{Path(command[0]).name} {command[1]} did not complete without diagnostics")


def coverage_filter(root):
    separator = r"[/\\]"
    workspace = separator.join(re.sub(r"([\\.^$*+?{}\[\]|()])", r"\\\1", part)
                               for part in root.as_posix().split("/"))
    prefix = f"^{workspace}{separator}(.+{separator})?"
    return (f"{prefix}(tests|examples|benches|test_runner){separator}|"
            rf"{prefix}(tests\.rs|[0-9a-zA-Z_-]+[_-]tests\.rs)$")


def profile_input(path):
    name = str(path)
    if "\r" in name or "\n" in name:
        raise ValueError(f"LLVM's profile list cannot represent this path: {name!r}")
    # llvm-profdata reads whole lines. A comma selects the weight,filename form.
    return f"1,{name}" if "," in name else name


def object_input(path):
    return f"-object {quote_response_path(path)}"


def export_object(root, directory, object_path, raw_profiles, profdata, cov):
    profile_flag = "-empty-profile"
    if raw_profiles:
        profiles = directory / "profiles.txt"
        merged = directory / "coverage.profdata"
        write_input(profiles, "".join(profile_input(path) + "\n" for path in raw_profiles))
        run_llvm([profdata, "merge", "-sparse", "-f", str(profiles), "-o", str(merged)], root,
                 directory / "llvm-profdata.stderr.log")
        profile_flag = f"-instr-profile={merged}"
    if object_path is None:
        # A marker-only instrumented process can leave a valid raw header
        # with neither counters nor coverage mappings.
        return None

    response = directory / "objects.rsp"
    write_input(response, object_input(object_path) + "\n")
    pending = directory / RAW_REPORT
    with pending.open("xb") as output:
        run_llvm([cov, "export", "-format=text", profile_flag, f"@{response}",
                  "-ignore-filename-regex", coverage_filter(root)], root, directory / "llvm-cov.stderr.log",
                 stdout=output)
    return pending


def export(root, inputs):
    inventory = json.loads((inputs / "binaries.json").read_text(encoding="utf-8"))
    scope = json.loads((inputs / SCOPE).read_text(encoding="utf-8"))
    target = (root / TARGET).resolve()
    build = inventory["rust-build-meta"]
    if Path(scope["build_target"]) != target or scope["target_triple"] != target_triple(build):
        raise ValueError("Coverage scope and Nextest inventory describe different build targets")
    packages, _ = workspace_packages(root)
    workspace_ids = {package["id"] for package in packages}
    names = set(scope["test_packages"])
    ordinary = {package["name"] for package in packages} - {"test_runner"}
    expected_scope = names == ordinary if scope["full_workspace"] else len(names) == 1 and names <= ordinary
    if not names or not expected_scope:
        raise ValueError("Coverage scope contains incorrect package names")
    selected_ids = {package["id"] for package in packages if package["name"] in names}
    objects = coverage_objects(inventory, target, workspace_ids, selected_ids)
    profdata, cov = llvm_tools(build)
    raw_profiles = sorted({path.resolve() for path in inputs.glob("*.profraw")})
    if not raw_profiles:
        raise ValueError("The current Nextest invocation produced no raw coverage profiles")
    if any(not path.is_file() or path.parent != inputs for path in raw_profiles):
        raise ValueError("The current Nextest invocation has a missing raw profile or one outside its run directory")
    objdump = os.environ.get("LLVM_OBJDUMP") or llvm_tool(build, "llvm-objdump")
    groups = attribute_profiles(objdump, root, inputs, objects, raw_profiles, run_llvm=run_llvm)
    export_dir = inputs / "exports"
    export_dir.mkdir()
    object_groups = {f"{index:04}": str(path) if path is not None else None
                     for index, path in enumerate(groups, start=1)}
    write_input(export_dir / "objects.json", json.dumps(object_groups, indent=2) + "\n")
    reports = []
    for group, (object_path, profiles) in zip(object_groups, groups.items()):
        group_dir = export_dir / group
        group_dir.mkdir()
        report = export_object(root, group_dir, object_path, profiles, profdata, cov)
        if report is not None:
            reports.append(report)
    merge_reports(reports, inputs / RAW_REPORT)
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("test", "export"))
    scope = parser.add_mutually_exclusive_group()
    scope.add_argument("-p", dest="package")
    scope.add_argument("--workspace", action="store_true")
    parser.add_argument("--exclude", choices=("test_runner",))
    parser.add_argument("--run-dir", required=True, type=Path)
    args = parser.parse_args(argv)
    if args.operation == "test" and not (args.package and args.exclude is None or args.workspace and args.exclude):
        parser.error("Select a package or the workspace with test_runner excluded")
    if args.operation == "export" and (args.package or args.workspace or args.exclude):
        parser.error("Export uses the test scope saved in the run directory")
    try:
        inputs = args.run_dir.resolve()
        if args.operation == "export":
            return export(REPO_ROOT, inputs)
        selection = ["-p", args.package] if args.package else ["--workspace", "--exclude", args.exclude]
        return run_tests(REPO_ROOT, inputs, selection)
    except KeyboardInterrupt:
        return 130
    except (OSError, subprocess.CalledProcessError, KeyError, TypeError, ValueError) as error:
        code = error.returncode if isinstance(error, subprocess.CalledProcessError) else 1
        if interrupted(code):
            return 130
        print(f"[ERROR] Coverage {args.operation} failed: {error}", file=sys.stderr)
        return code if code > 0 else 1


if __name__ == "__main__":
    sys.exit(main())

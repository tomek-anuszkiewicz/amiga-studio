"""Build and measure the selected component workloads."""

import argparse
import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path
from uuid import uuid4

from repository import REPO_ROOT


CPU_TARGET = ("test_runner", "bench_instructions")
AGNUS_TARGET = ("agnus", "bench_agnus")
COMPONENT_TARGET = ("machine_loop", "bench_components")
DENISE_TARGET = ("denise", "bench_denise")
AGNUS_CASES = (
    "BLT-01", "BLT-02", "BLT-03", "BLT-04-inclusive", "BLT-04-exclusive",
    "BLT-05", "BLT-06", "BLT-07-down-right", "BLT-07-up-left", "COP-01",
)
COMPONENT_CASES = (
    "COP-02", "AGN-01-light", "AGN-01-contended", "AGN-02-lores", "AGN-02-hires",
    "AGN-03", "AGN-04-pal", "AGN-04-ntsc", "AGN-05-audio", "AGN-05-disk-read",
    "AGN-05-disk-write", "PAU-01-active", "PAU-01-quiet", "PAU-02-filter-off",
    "PAU-02-filter-on", "PAU-03-read-empty", "PAU-03-read-queued", "PAU-03-write",
    "PAU-04-stable", "PAU-04-changing",
    "MEM-01-contiguous", "MEM-01-stride", "MEM-02-ready", "MEM-02-contention",
    "CIA-01-stopped", "CIA-01-cascade", "PORT-01-idle", "PORT-01-active",
    "KEY-01-idle", "KEY-01-active",
)
DENISE_CASES = (
    "DEN-01-lores", "DEN-01-hires", "DEN-02-separated", "DEN-02-overlap",
    "DEN-03-dual-playfield", "DEN-03-ham", "DEN-03-ehb", "DEN-03-blank",
    "DEN-04-separated", "DEN-04-attached", "FRM-01-progressive", "FRM-01-interlaced-exchange",
)
COMPONENTS = {
    "cpu": (CPU_TARGET, ("cpu/rle_roundtrip",)),
    "agnus": (AGNUS_TARGET, AGNUS_CASES),
    "machine_loop": (COMPONENT_TARGET, COMPONENT_CASES),
    "denise": (DENISE_TARGET, DENISE_CASES),
}
CASES = {case_id: target for target, case_ids in COMPONENTS.values() for case_id in case_ids}
FIXTURE_FILES = {
    AGNUS_TARGET: ("crates/agnus/benches/**/*.rs", "crates/agnus/test_support/chip_ram.rs"),
    COMPONENT_TARGET: ("crates/machine_loop/benches/bench_components/**/*.rs",),
    DENISE_TARGET: ("crates/denise/benches/**/*.rs",),
}


def command(args):
    return subprocess.run(
        args, cwd=REPO_ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace"
    )


def checked_output(args):
    result = command(args)
    if result.returncode:
        raise ValueError(f"{args[0]} exited with code {result.returncode}: {result.stderr.strip()}")
    return result.stdout.strip()


def build_target(package, target):
    lines = checked_output([
        "cargo", "bench", "--locked", "--no-run", "-p", package, "--bench", target,
        "--message-format=json-render-diagnostics",
    ])
    artifact = None
    for line in lines.splitlines():
        message = json.loads(line)
        if (message["reason"] == "compiler-artifact" and message["target"]["name"] == target
                and "bench" in message["target"]["kind"]):
            artifact = message
    if not artifact or not artifact["executable"]:
        raise ValueError(f"Cargo did not report the {target} executable")
    return Path(artifact["executable"]), artifact["profile"]


def build_overrides_present():
    settings = {
        "RUSTC", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTC", "CARGO_BUILD_RUSTFLAGS", "CARGO_BUILD_TARGET",
    }
    return any(
        name in settings or name.startswith("CARGO_PROFILE_")
        or (name.startswith("CARGO_TARGET_") and name.endswith(("_RUSTFLAGS", "_LINKER", "_RUNNER")))
        for name, value in os.environ.items() if value
    )


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def write_json(path, data):
    with path.open("x", encoding="utf-8") as output:
        json.dump(data, output, indent=2, allow_nan=False)
        output.write("\n")


def cpu_attempt(raw, case_id, duration_ms, series):
    if (raw["schema_version"] != 2 or raw["case_id"] != case_id
            or raw["duration_ms"] != duration_ms or raw["series"] != series):
        raise ValueError("CPU workload returned a different case or protocol")
    result = raw["result"]
    if result["units_per_run"] != 1 or raw["unit"] != "block round trip":
        raise ValueError("CPU workload returned a different work unit")
    return {
        "workload": {
            "unit": raw["unit"],
            "expected_units": result["units_per_run"],
            "instructions_per_batch": result["instructions_per_run"],
            "clocks_per_batch": result["clocks_per_run"],
            "fixture": raw["fixture"],
        },
        "protocol": {"name": raw["protocol"], "minimum_ms": duration_ms, "sample_count": series},
        "samples": [
            {"elapsed_ns": row["elapsed_ns"], "batches": row["runs"], "units": row["runs"]}
            for row in result["samples"]
        ],
    }


def fixture_digest(target):
    paths = sorted({path for pattern in FIXTURE_FILES[target] for path in REPO_ROOT.glob(pattern)})
    if not paths:
        raise ValueError(f"No fixture sources for {target[1]}")
    digest = hashlib.sha256()
    for path in paths:
        digest.update(path.relative_to(REPO_ROOT).as_posix().encode("utf-8"))
        digest.update(bytes.fromhex(sha256(path)))
    return digest.hexdigest()


def component_attempt(raw, case_id, duration_ms, series):
    [case] = raw["cases"]
    if (raw["schema_version"] != 1 or case["id"] != case_id
            or raw["min_ms"] != duration_ms or raw["series"] != series):
        raise ValueError("Component benchmark returned a different case or protocol")
    return {
        "workload": {
            "unit": case["unit"],
            "expected_units": case["expected_per_batch"]["units"],
            "expected_per_batch": case["expected_per_batch"],
            "fixture": {"id": case["fixture_id"], "source_sha256": fixture_digest(CASES[case_id])},
        },
        "protocol": {"name": raw["protocol"], "minimum_ms": duration_ms, "sample_count": series},
        "samples": [
            {"elapsed_ns": row["elapsed_ns"], "batches": row["batches"],
             "units": row["observed"]["units"]}
            for row in case["samples"]
        ],
    }


def measure_case(binary, case_id, duration_ms, series, directory):
    path = directory / (case_id.replace("/", "-") + ".json")
    if CASES[case_id] == CPU_TARGET:
        args = ["--measure-workload", case_id, str(duration_ms), str(series), str(path)]
        normalize = cpu_attempt
    else:
        args = ["--case", case_id, "--min-ms", str(duration_ms), "--series", str(series),
                "--output", str(path)]
        normalize = component_attempt
    start = time.perf_counter()
    try:
        result = command([str(binary), *args])
    except OSError as error:
        return {"status": "unverified", "reason": str(error)}
    attempt = {"elapsed_seconds": time.perf_counter() - start, "exit_code": result.returncode}
    if result.returncode:
        attempt.update(status="incorrect" if result.returncode == 3 else "unverified",
                       reason=result.stderr.strip() or "benchmark did not complete")
        return attempt
    attempt["raw_report"] = path.name
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
        attempt.update(normalize(raw, case_id, duration_ms, series))
    except (OSError, KeyError, TypeError, ValueError) as error:
        attempt.update(status="unverified", reason=f"invalid benchmark report: {error}")
    else:
        attempt["status"] = "ok"
    return attempt


def measure(case_ids, duration_ms, series, directory):
    return measure_selection(dict.fromkeys(case_ids, (duration_ms, series)), directory)


def measure_selection(settings, directory):
    directory.mkdir(parents=True, exist_ok=False)
    checkout = {
        "base_revision": checked_output(["git", "rev-parse", "HEAD"]),
        "working_changes": bool(checked_output(["git", "status", "--porcelain"])),
    }
    environment = {
        "rustc": checked_output(["rustc", "--version"]),
        "cargo_profile": "bench",
        "cargo_config_sha256": sha256(REPO_ROOT / ".cargo/config.toml"),
        "local_build_overrides_present": build_overrides_present(),
    }
    start = time.perf_counter()
    builds = {}
    binaries = {}
    for package, target in dict.fromkeys(CASES[case_id] for case_id in settings):
        build_start = time.perf_counter()
        try:
            path, profile = build_target(package, target)
            builds[target] = {"executable_sha256": sha256(path), "profile": profile}
            binaries[target] = path
        except (OSError, ValueError) as error:
            builds[target] = {"reason": str(error)}
        builds[target]["elapsed_seconds"] = time.perf_counter() - build_start

    cases = {}
    for case_id, (duration_ms, series) in settings.items():
        _, target = CASES[case_id]
        if target in binaries:
            attempt = measure_case(binaries[target], case_id, duration_ms, series, directory)
        else:
            attempt = {"status": "unverified", "reason": builds[target]["reason"]}
        attempt.update(checkout,
                       environment={**environment, "profile": builds[target].get("profile")},
                       build=builds[target])
        cases[case_id] = [attempt]
    return {
        "schema_version": 1,
        "elapsed_seconds": time.perf_counter() - start,
        "builds": builds,
        "cases": cases,
    }


def positive_int(value):
    result = int(value)
    if result <= 0:
        raise argparse.ArgumentTypeError("must be positive")
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inventory", action="store_true", help="list components and exact case IDs without building")
    parser.add_argument("--case", action="append", choices=CASES, help="select one or more cases")
    parser.add_argument("--minimum-ms", type=positive_int)
    parser.add_argument("--series", type=positive_int)
    output = parser.add_mutually_exclusive_group()
    output.add_argument("--output", type=Path, help="new directory for the raw run")
    output.add_argument("--results-parent", type=Path, help="parent directory for a fresh measurement directory")
    args = parser.parse_args(argv)
    if args.inventory:
        if any(value is not None for value in (args.case, args.minimum_ms, args.series, args.output, args.results_parent)):
            parser.error("--inventory accepts no measurement options")
        for component, (_, case_ids) in COMPONENTS.items():
            print(component)
            for case_id in case_ids:
                print(f"  {case_id}")
        return 0
    if args.minimum_ms is None or args.series is None:
        parser.error("measurement requires --minimum-ms and --series")
    cases = args.case or list(CASES)
    if len(cases) != len(set(cases)):
        parser.error("select each case only once")
    parent = args.results_parent or REPO_ROOT / ".agent/tmp/component-performance"
    directory = (parent / f"measurement-{uuid4().hex}" if args.output is None else args.output).resolve()
    try:
        report = measure(cases, args.minimum_ms, args.series, directory)
        write_json(directory / "attempts.json", report)
    except (OSError, ValueError) as error:
        print(f"Component performance measurement failed: {error}", file=sys.stderr)
        return 1
    for case_id, [attempt] in report["cases"].items():
        print(f"{case_id}: {attempt['status']}")
    print(f"Attempt report: {directory / 'attempts.json'}")
    return int(any(items[0]["status"] != "ok" for items in report["cases"].values()))


if __name__ == "__main__":
    sys.exit(main())

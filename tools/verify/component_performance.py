"""List component workloads and build their native benchmark targets."""

import hashlib
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.native_pgo import cargo_artifact, prepare_native_build
from tools.repository import REPO_ROOT

from performance_evidence import benchmark_cargo_environment, incremental_override_present, sha256


CPU_TARGET = ("cpu_tests", "bench_instructions")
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


def inventory(group=None):
    if group is not None and group not in COMPONENTS:
        raise ValueError(f"Unknown component benchmark group: {group}")
    catalog = Path(__file__).with_suffix(".md").read_text(encoding="utf-8")
    descriptions = dict(re.findall(r"^\| `([^`]+)` \| ([^|]+?) \|", catalog, re.MULTILINE))
    if descriptions.keys() != CASES.keys():
        raise ValueError("The component documentation differs from the benchmark inventory.")
    return [
        {"case_id": case_id, "group": name, "platform": "native", "description": descriptions[case_id]}
        for name, (_, case_ids) in COMPONENTS.items() if group is None or group == name
        for case_id in case_ids
    ]


def command(args, *, env=None):
    return subprocess.run(
        args, cwd=REPO_ROOT, env=env, capture_output=True, text=True, encoding="utf-8", errors="replace"
    )


def checked_output(args, *, env=None):
    result = command(args, env=env)
    if result.returncode:
        raise ValueError(f"{args[0]} exited with code {result.returncode}: {result.stderr.strip()}")
    return result.stdout.strip()


def build_target(package, target, *, training=None):
    arguments = [
        "cargo", "bench", "--locked", "--no-run", "-p", package, "--bench", target,
        "--message-format=json",
    ]
    if training is not None:
        return training.build(package, "bench", target, "bench", (), arguments)
    build = prepare_native_build(REPO_ROOT, package=package, kind="bench", name=target, cargo_profile="bench",
                                 environment=benchmark_cargo_environment())
    output = checked_output([*arguments, "--target", build.target], env=build.environment)
    artifact = cargo_artifact(output, build.settings)
    binary = (REPO_ROOT / artifact["executable"]).resolve()
    return binary, artifact["profile"], build.artifact_identity(binary, artifact["profile"])


def build_overrides_present():
    settings = {
        "RUSTC", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTC", "CARGO_BUILD_RUSTFLAGS", "CARGO_BUILD_TARGET",
    }
    return incremental_override_present() or any(
        name in settings or name.startswith("CARGO_PROFILE_")
        or (name.startswith("CARGO_TARGET_") and name.endswith(("_RUSTFLAGS", "_LINKER", "_RUNNER")))
        for name, value in os.environ.items() if value
    )



def fixture_digest(target):
    paths = sorted({path for pattern in FIXTURE_FILES[target] for path in REPO_ROOT.glob(pattern)})
    if not paths:
        raise ValueError(f"No fixture sources for {target[1]}")
    digest = hashlib.sha256()
    for path in paths:
        digest.update(path.relative_to(REPO_ROOT).as_posix().encode("utf-8"))
        digest.update(bytes.fromhex(sha256(path)))
    return digest.hexdigest()

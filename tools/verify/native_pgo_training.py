"""Train a provisional native PGO profile using the verified workload recipe."""

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path[:0] = [str(Path(__file__).resolve().parents[2]), str(Path(__file__).resolve().parents[2] / "tests")]
from commit_handoff import locator, read_document, reference, snapshot
from performance_batch import staged_identity
from performance_evidence import publish_report
from tools.native_pgo import (
    FLAG_SEPARATOR, PROFILE_STORE, artifact_spec, cargo_artifact, cargo_training_settings, direct_pgo_environment,
    sha256, source_identity,
)
from tools.repository import REPO_ROOT


RECIPE = "full-native-62"
RECIPE_COUNTS = {"component": 53, "engine": 6, "game": 3}
TRAINING_ROOT = Path(".agent/tmp/verification/native-pgo-training")
BUILD_TIMEOUT = 1200


def matching_build_settings(builds, settings):
    return [build for build in builds if build == {**settings, "artifact": build["artifact"]}]


def qualified_builds(root, group, settings):
    if settings["target"] != group["target"] or settings["compiler"] != group["compiler"]:
        raise ValueError("The effective target or compiler differs from the native slowdown group.")
    manifest, _ = read_document(root / PROFILE_STORE / "manifest.json")
    if manifest.get("schema") != 1:
        raise ValueError("The training candidate has no compatible native PGO manifest.")
    digest = group["profile_sha256"]
    matches = [entry for entry in manifest["profiles"] if entry["sha256"] == digest]
    if len(matches) != 1:
        raise ValueError(f"Native profile {digest} has no unique qualification group.")
    qualified = matching_build_settings(matches[0]["qualified_builds"], settings)
    if not qualified:
        raise ValueError(f"Native profile {digest} has no builds for the effective settings.")
    return qualified


class Training:
    """Supply instrumented artifacts and write one private counter set per workload."""

    def __init__(self, root, directory, group, target):
        self.root = root
        self.directory = directory
        self.artifacts = []
        self.environment_base = direct_pgo_environment()
        self.settings, self.profdata = cargo_training_settings(root, target, self.environment_base)
        self.qualification = qualified_builds(root, group, self.settings) if group is not None else None
        self.target = self.settings["target"]
        self.default_raw = directory / "default-raw"
        self.default_raw.mkdir()
        target_dir = str(directory / "target")
        self.cargo_environment = {
            **self.environment_base, "CARGO_TARGET_DIR": target_dir, "CARGO_BUILD_BUILD_DIR": target_dir,
            "CARGO_ENCODED_RUSTFLAGS": FLAG_SEPARATOR.join(
                (*self.settings["rustflags"], "-C", f"profile-generate={self.default_raw}")
            ),
            "LLVM_PROFILE_FILE": str(self.default_raw / "%m-%p.profraw"),
        }

    def build(self, package, kind, name, cargo_profile, features, command):
        settings = {**self.settings, "artifact": artifact_spec(package, kind, name, cargo_profile, features)}
        if self.qualification is not None and settings not in self.qualification:
            raise ValueError(f"{self.target} {package}/{name} is outside the profile's qualified settings.")
        print(f"[TRAIN BUILD] {package}/{name}", flush=True)
        logs = self.directory / "build"
        logs.mkdir(exist_ok=True)
        output = logs / f"{package}-{name}.jsonl"
        diagnostics = logs / f"{package}-{name}.log"
        with output.open("wb") as stdout, diagnostics.open("wb") as stderr:
            result = subprocess.run([*command, "--target", self.target], cwd=self.root, env=self.cargo_environment,
                                    stdout=stdout, stderr=stderr, timeout=BUILD_TIMEOUT)
        if result.returncode:
            raise ValueError(f"Instrumented build of {package}/{name} exited with code {result.returncode}. "
                             f"See {locator(self.root, diagnostics)} and {locator(self.root, output)}.")
        artifact = cargo_artifact(output.read_text(encoding="utf-8"), settings)
        binary = (self.root / artifact["executable"]).resolve()
        if not binary.is_relative_to(self.directory / "target"):
            raise ValueError(f"Cargo reported an instrumented executable outside its isolated target for {name}.")
        identity = {"sha256": sha256(binary), "cargo_lock_sha256": sha256(self.root / "Cargo.lock"),
                    "pgo": {"mode": "profile-generate", "profile_sha256": None, "settings": settings}}
        self.artifacts.append({"path": locator(self.root, binary), **identity})
        return binary, artifact["profile"], identity

    def raw_directory(self, case_id, operation):
        return self.directory / "raw" / case_id.replace("/", "-") / operation.removeprefix("--")

    def environment(self, case_id, operation):
        directory = self.raw_directory(case_id, operation)
        directory.mkdir(parents=True, exist_ok=True)
        return {**self.environment_base, "LLVM_PROFILE_FILE": str(directory / "%m-%p.profraw")}

    def collect(self, case_id, operation):
        files = sorted(self.raw_directory(case_id, operation).glob("*.profraw"))
        if not files or any(path.stat().st_size <= 0 for path in files):
            raise ValueError(f"{case_id} did not produce a complete set of LLVM counters.")
        return [reference(self.root, path) for path in files]

    def merge(self, cases):
        inputs = self.directory / "profile-inputs.txt"
        paths = []
        for record in cases:
            for raw in record["raw"]:
                path = (self.root / raw["path"]).resolve()
                if not path.is_relative_to(self.directory / "raw") or sha256(path) != raw["sha256"]:
                    raise ValueError(f"LLVM counters changed before merging {record['case_id']}.")
                paths.append(path.relative_to(self.directory).as_posix())
        if len(set(paths)) != len(paths):
            raise ValueError("Multiple workloads reported the same LLVM counter file.")
        inputs.write_text("\n".join(paths) + "\n", encoding="utf-8")
        profile = self.directory / "emulator.profdata"
        log = self.directory / "merge.log"
        with log.open("wb") as diagnostics:
            result = subprocess.run(
                [self.profdata, "merge", "--failure-mode=any", "--input-files", inputs.name, "-o", profile.name],
                cwd=self.directory, env=self.environment_base, stdout=diagnostics, stderr=diagnostics,
            )
        if result.returncode or not profile.is_file() or profile.stat().st_size <= 0:
            raise ValueError(f"LLVM profile merge failed. See {locator(self.root, log)}.")
        summary = self.directory / "profile-summary.txt"
        with summary.open("wb") as output:
            result = subprocess.run([self.profdata, "show", profile.name], cwd=self.directory,
                                    env=self.environment_base, stdout=output, stderr=subprocess.STDOUT)
        if result.returncode:
            raise ValueError(f"LLVM could not read the merged profile. See {locator(self.root, summary)}.")
        return {**reference(self.root, profile), "size": profile.stat().st_size}


def collect_workload(training, report, runner, case, case_id, backend):
    print(f"[TRAIN RUN] {case_id}", flush=True)
    inputs = runner.evidence_inputs(case)
    result = runner.run_case(case)
    if result.get("verdict") == "interrupted":
        raise KeyboardInterrupt
    if (result.get("case_id") != case_id or result.get("inputs") != inputs
            or result.get("verdict") != "measured" or not result.get("peak")):
        raise ValueError(f"{case_id} training workload did not validate: {result.get('reason') or 'invalid evidence'}")
    if backend == "component" and result.get("functional_checks") != "passed":
        raise ValueError(f"{case_id} training has no passing component workload check.")
    artifact = inputs["artifact"]
    if artifact["pgo"]["mode"] != "profile-generate" or not any(
        artifact["sha256"] == built["sha256"] and artifact["pgo"] == built["pgo"]
        for built in training.artifacts
    ):
        raise ValueError(f"{case_id} did not use the prepared instrumented artifact.")
    operation = "--measure-peak" if backend == "component" else "measure"
    report["cases"].append({"case_id": case_id, "backend": backend,
                            "inputs": inputs, "raw": training.collect(case_id, operation)})


def train(root, directory, group, candidate, *, target=None, candidate_index=None):
    """Run the full recipe without changing the selected profile in the manifest."""
    from component_performance import CASES as COMPONENT_CASES
    from component_performance_peak import prepare as prepare_components
    from fps.peak import prepare as prepare_fps
    from fps.selection import CASES as FPS_CASES

    directory.mkdir(parents=True, exist_ok=True)
    report_path = directory / "training.json"
    if report_path.exists():
        raise ValueError("Native PGO training requires a fresh run directory.")
    fps_cases = tuple(case for case in FPS_CASES if case.platform == "native")
    counts = {"component": len(COMPONENT_CASES),
              **{name: sum(case.group == name for case in fps_cases) for name in ("engine", "game")}}
    if counts != RECIPE_COUNTS:
        raise ValueError(f"The native PGO workloads do not match {RECIPE}: {counts}.")
    before = source_identity(root, os.environ)
    report = {"schema": 1, "status": "training", "recipe": RECIPE, "counts": counts, "candidate": candidate,
              "active_sha256": group["profile_sha256"] if group else None, "cases": []}
    if candidate_index is not None:
        report["candidate_index_sha256"] = candidate_index
    try:
        # Use the same implicit target resolution as the stored-profile builds during refresh.
        training = Training(root, directory, group, target)
        if group is None and not training.target.endswith("-windows-msvc"):
            raise ValueError("Native PGO profile maintenance requires a Windows MSVC target.")
        report.update(target=training.target, compiler=training.settings["compiler"],
                      llvm_profdata={"name": training.profdata.name, "sha256": sha256(training.profdata)},
                      artifacts=training.artifacts)
        options = {"calibration": True, "run_directory": directory, "training": training}
        fps = prepare_fps(directory / "fps", fps_cases, **options)
        components = prepare_components(directory / "component", COMPONENT_CASES, **options)
        for case in fps_cases:
            collect_workload(training, report, fps, case, case.id, "fps")
        for case_id in COMPONENT_CASES:
            collect_workload(training, report, components, case_id, case_id, "component")
        if source_identity(root, os.environ) != before:
            raise ValueError("The native PGO training inputs changed before merge.")
        provisional = training.merge(report["cases"])
        if source_identity(root, os.environ) != before:
            raise ValueError("The native PGO training inputs changed during merge.")
        report.update(status="passed", provisional=provisional)
    except KeyboardInterrupt:
        report["status"] = "interrupted"
        raise
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError, KeyError, TypeError) as error:
        report.update(status="failed", reason=str(error))
        raise
    finally:
        publish_report(report, report_path)
    return {
        "active_sha256": report["active_sha256"], "target": training.target, "candidate": candidate,
        "qualified_builds": training.qualification,
        "trained_builds": [artifact["pgo"]["settings"] for artifact in training.artifacts],
        "provisional": provisional,
        "training": {"recipe": RECIPE, "case_count": len(report["cases"]), "status": "passed",
                     "report": reference(root, report_path), "llvm_profdata": report["llvm_profdata"]},
    }


def main():
    parser = argparse.ArgumentParser(description="Train a native PGO profile for release qualification.")
    parser.add_argument("--target", help="Cargo target that this host can execute")
    args = parser.parse_args()
    root = REPO_ROOT
    if Path.cwd().resolve() != root:
        parser.error("Run from the root of the checkout whose native profile you want to train.")
    base = root / TRAINING_ROOT
    base.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="run-", dir=base))
    candidate = snapshot(root)
    index = staged_identity(root)
    try:
        result = train(root, directory, None, candidate, target=args.target, candidate_index=index)
        if snapshot(root) != candidate or staged_identity(root) != index:
            raise ValueError("The working files or staged candidate changed during native PGO training.")
        result["candidate_index_sha256"] = index
        publish_report(result, directory / "provisional.json")
    except KeyboardInterrupt:
        print("[INTERRUPTED] Native PGO training.", file=sys.stderr)
        return 130
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError, KeyError, TypeError) as error:
        print(f"[FAILED] {error}\nTraining report: {locator(root, directory / 'training.json')}", file=sys.stderr)
        return 1
    print(f"[TRAINED] Provisional profile {result['provisional']['sha256']}")
    print(f"[INFO] Training result: {locator(root, directory / 'provisional.json')}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

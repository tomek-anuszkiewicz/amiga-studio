"""Train a fresh Native Final profile using the verified workload recipe."""

from pathlib import Path
import subprocess
import sys

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(REPO_ROOT), str(REPO_ROOT / "tests"), str(REPO_ROOT / "tools/verify")]
from tools.native_pgo import (
    artifact_spec, cargo_artifact, cargo_diagnostics, cargo_messages, cargo_training_settings, direct_pgo_environment,
    native_environment, pgo_link_arguments, sha256, source_identity,
)
from tools.verify.performance_evidence import publish_report


RECIPE = "full-native-62"
RECIPE_COUNTS = {"component": 53, "engine": 6, "game": 3}
BUILD_TIMEOUT = 1200


class Training:
    """Supply instrumented artifacts and write one private counter set per workload."""

    def __init__(self, root, directory, target):
        self.root = root
        self.directory = directory
        self.artifacts = []
        self.environment_base = direct_pgo_environment()
        self.settings, self.profdata = cargo_training_settings(root, target, self.environment_base)
        self.target = self.settings["target"]
        if not self.target.endswith("-windows-msvc"):
            raise ValueError("Native Final requires a Windows MSVC target.")
        self.default_raw = directory / "default-raw"
        self.default_raw.mkdir()
        target_dir = str(directory / "target")
        self.cargo_environment = {
            **self.environment_base, "CARGO_TARGET_DIR": target_dir, "CARGO_BUILD_BUILD_DIR": target_dir,
            "LLVM_PROFILE_FILE": str(self.default_raw / "%m-%p.profraw"),
        }

    def build(self, package, kind, name, cargo_profile, features, command):
        requested = tuple(features)
        if package in {"gui", "agnus", "machine_loop"}:
            requested = (*requested, "final")
        dependency_features = ("agnus/final",) if package == "cpu_tests" else ()
        # The command already contains the ordinary features. Cargo adds its
        # feature options, so pass only the new requests here.
        extra_features = (*requested[len(features):], *dependency_features)
        command = [*command, "--target", self.target, "-vv"]
        if extra_features:
            command.extend(("--features", ",".join(extra_features)))
        settings = {**self.settings, "lto": "fat",
                    "artifact": artifact_spec(package, kind, name, cargo_profile, requested)}
        pgo_flag = f"profile-generate={self.default_raw}"
        environment = native_environment(self.cargo_environment, settings, cargo_profile, "fat", pgo_flag=pgo_flag)
        print(f"[TRAIN BUILD] {package}/{name}", file=sys.stderr, flush=True)
        logs = self.directory / "build"
        logs.mkdir(exist_ok=True)
        output = logs / f"{package}-{name}.jsonl"
        diagnostics = logs / f"{package}-{name}.log"
        with output.open("wb") as stdout:
            result = subprocess.run(command, cwd=self.root, env=environment, stdout=stdout, stderr=subprocess.PIPE,
                                    encoding="utf-8", errors="replace", timeout=BUILD_TIMEOUT)
        diagnostics.write_text(cargo_diagnostics(result.stderr), encoding="utf-8")
        if result.returncode:
            raise ValueError(f"Instrumented build of {package}/{name} exited with code {result.returncode}. "
                             f"See {self.locator(diagnostics)} and {self.locator(output)}.")
        pgo_link_arguments(result.stderr, name, pgo_flag)
        messages = output.read_text(encoding="utf-8")
        artifact = cargo_artifact(messages, settings, check_pgo=True)
        if dependency_features:
            agnus = [row for row in cargo_messages(messages)
                     if row.get("reason") == "compiler-artifact" and row["target"]["name"] == "agnus"]
            if not agnus or any("final" not in row["features"] for row in agnus):
                raise ValueError(f"Cargo did not report agnus/final for {package}/{name}.")
        binary = (self.root / artifact["executable"]).resolve()
        if not binary.is_relative_to(self.directory / "target"):
            raise ValueError(f"Cargo reported an instrumented executable outside its isolated target for {name}.")
        identity = {"sha256": sha256(binary), "cargo_lock_sha256": sha256(self.root / "Cargo.lock"),
                    "profile": artifact["profile"], "lto": "fat", "pgo": {"mode": "profile-generate", "profile_sha256": None,
                                          "settings": settings}}
        self.artifacts.append({"path": self.locator(binary), **identity,
                               "dependency_features": list(dependency_features),
                               "rustflags": [*settings["rustflags"], "-C",
                                             f"profile-generate={self.locator(self.default_raw)}"]})
        return binary, artifact["profile"], identity

    def locator(self, path):
        return path.relative_to(self.root).as_posix()

    def reference(self, path):
        return {"path": self.locator(path), "sha256": sha256(path)}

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
        return [self.reference(path) for path in files]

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
            raise ValueError(f"LLVM profile merge failed. See {self.locator(log)}.")
        summary = self.directory / "profile-summary.txt"
        with summary.open("wb") as output:
            result = subprocess.run([self.profdata, "show", profile.name], cwd=self.directory,
                                    env=self.environment_base, stdout=output, stderr=subprocess.STDOUT)
        if result.returncode:
            raise ValueError(f"LLVM could not read the merged profile. See {self.locator(summary)}.")
        return {**self.reference(profile), "size": profile.stat().st_size}


def collect_workload(training, report, runner, case, case_id, backend):
    print(f"[TRAIN RUN] {case_id}", file=sys.stderr, flush=True)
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
        all(built[key] == artifact[key] for key in ("sha256", "cargo_lock_sha256", "profile", "lto", "pgo"))
        for built in training.artifacts
    ):
        raise ValueError(f"{case_id} did not use the prepared instrumented artifact.")
    operation = "--measure-peak" if backend == "component" else "measure"
    report["cases"].append({"case_id": case_id, "backend": backend,
                            "inputs": inputs, "raw": training.collect(case_id, operation)})


def train(root, directory, *, target=None):
    """Train a fresh profile for one Native Final build in an isolated directory."""
    from component_performance import CASES as COMPONENT_CASES
    from component_performance_peak import prepare as prepare_components
    from fps.execution import read_kickstart
    from fps.peak import game_desktop, prepare as prepare_fps
    from fps.selection import CASES as FPS_CASES

    report_path = directory / "training.json"
    if report_path.exists():
        raise ValueError("Native PGO training requires a fresh run directory.")
    fps_cases = tuple(case for case in FPS_CASES if case.platform == "native")
    counts = {"component": len(COMPONENT_CASES),
              **{name: sum(case.group == name for case in fps_cases) for name in ("engine", "game")}}
    if counts != RECIPE_COUNTS:
        raise ValueError(f"The native PGO workloads do not match {RECIPE}: {counts}.")
    before = source_identity(root, {})
    lockfile = sha256(root / "Cargo.lock")
    report = {"schema": 1, "status": "training", "recipe": RECIPE, "counts": counts, "source": before,
              "cargo_lock_sha256": lockfile, "cases": []}
    try:
        if sys.platform != "win32" or (target is not None and not target.endswith("-windows-msvc")):
            raise ValueError("Native Final requires Windows and a Windows MSVC target.")
        training = Training(root, directory, target)
        report.update(target=training.target, compiler=training.settings["compiler"],
                      llvm_profdata={"name": training.profdata.name, "sha256": sha256(training.profdata)},
                      artifacts=training.artifacts)
        read_kickstart(root)
        game_desktop()
        options = {"calibration": True, "run_directory": directory, "training": training}
        fps = prepare_fps(directory / "fps", fps_cases, **options)
        components = prepare_components(directory / "component", COMPONENT_CASES, **options)
        for case in fps_cases:
            collect_workload(training, report, fps, case, case.id, "fps")
        for case_id in COMPONENT_CASES:
            collect_workload(training, report, components, case_id, case_id, "component")
        if len(training.artifacts) != 7:
            raise ValueError("Native Final training requires seven instrumented build targets.")
        if source_identity(root, {}) != before or sha256(root / "Cargo.lock") != lockfile:
            raise ValueError("The native PGO training inputs changed before merge.")
        profile = training.merge(report["cases"])
        if source_identity(root, {}) != before or sha256(root / "Cargo.lock") != lockfile:
            raise ValueError("The native PGO training inputs changed during merge.")
        report.update(status="passed", profile=profile)
    except KeyboardInterrupt:
        report["status"] = "interrupted"
        raise
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError, KeyError, TypeError) as error:
        report.update(status="failed", reason=str(error))
        raise
    finally:
        publish_report(report, report_path)
    return training, report

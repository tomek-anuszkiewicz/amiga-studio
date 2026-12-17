"""Prepare, measure and compare native component performance workloads."""

from dataclasses import dataclass, field
import hashlib
from pathlib import Path
import re
import struct
import subprocess
import time

from component_performance import (
    CASES, CPU_TARGET, REPO_ROOT, build_overrides_present, build_target, checked_output, fixture_digest,
)
from component_performance_peak_compare import (
    comparison, parse_json, read_json, validate_compatibility, validate_reference,
    validate_reference_case,
)
from performance_evidence import ordinary_build_settings, publish_report, sha256, source_identity

REFERENCE = REPO_ROOT / "benchmarks/component_performance_reference.json"
PROTOCOL = {
    "name": "component-peak-v1",
    "warmup_ns": 250_000_000,
    "observation_ns": 2_500_000_000,
    "minimum_window_ns": 250_000_000,
    "window_step": "one verified batch",
    "statistic": "minimum execution time per verified unit",
}
TRACE_MAGIC = b"AMIGACP1"
TRACE_HEADER = struct.Struct("<8sQ")
TRACE_ROW = struct.Struct("<QQQ")
BENCHMARK_TIMEOUT_SECONDS = 60


def expected_units(workload):
    units = workload["expected_per_batch"]["units"]
    if type(units) is not int or units <= 0:
        raise ValueError("Expected batch size must be a positive number of work units.")
    return units


def calculate_peak(trace, units):
    if len(trace) <= TRACE_HEADER.size or (len(trace) - TRACE_HEADER.size) % TRACE_ROW.size:
        raise ValueError("Incomplete component trace or partial batch record.")
    magic, warmup_ns = TRACE_HEADER.unpack_from(trace)
    if magic != TRACE_MAGIC or warmup_ns < PROTOCOL["warmup_ns"]:
        raise ValueError("Incompatible trace format or incomplete warmup.")
    horizon = PROTOCOL["observation_ns"]
    minimum = PROTOCOL["minimum_window_ns"]
    walls, execution = [0], [0]
    for end, elapsed, verified in TRACE_ROW.iter_unpack(memoryview(trace)[TRACE_HEADER.size:]):
        if verified != units:
            raise ValueError("Batch verified work differs from the workload.")
        if walls[-1] >= horizon or not 0 < elapsed <= end - walls[-1]:
            raise ValueError("Invalid wall-time boundary or execution duration.")
        walls.append(end)
        execution.append(execution[-1] + elapsed)
    if walls[-1] < horizon:
        raise ValueError("Incomplete component observation interval.")

    # Prefix sums and a moving endpoint consider one window per start. Since
    # every batch has the same verified unit count, cross-multiplication keeps
    # the winning rate comparison exact and preserves the earlier start on ties.
    last = len(walls) - 1 - (walls[-1] > horizon)
    best = None
    end = 1
    for start in range(last):
        while end <= last and walls[end] - walls[start] < minimum:
            end += 1
        if end > last:
            break
        elapsed = execution[end] - execution[start]
        count = (end - start) * units
        if best is None or elapsed * best["verified_units"] < best["execution_ns"] * count:
            best = {
                "start_wall_ns": walls[start], "end_wall_ns": walls[end],
                "start_batch": start, "end_batch": end,
                "execution_ns": elapsed, "verified_units": count,
            }
    if best is None:
        raise ValueError("No complete component timing window.")
    best.update(
        ns_per_unit=best["execution_ns"] / best["verified_units"],
        units_per_second=best["verified_units"] * 1_000_000_000 / best["execution_ns"],
    )
    return {
        "warmup_wall_ns": warmup_ns,
        "elapsed_wall_ns": walls[-1],
        "execution_ns": execution[-1],
        "verified_batches": len(walls) - 1,
        "verified_units": (len(walls) - 1) * units,
        "peak": best,
    }


def locator(path):
    return path.relative_to(REPO_ROOT).as_posix() if path.is_relative_to(REPO_ROOT) else str(path)


def run_binary(binary, operation, case_id, directory, *, env=None):
    return subprocess.run(
        [str(binary), operation, case_id, str(directory)], cwd=REPO_ROOT, capture_output=True,
        env=env, text=True, encoding="utf-8", errors="replace", timeout=BENCHMARK_TIMEOUT_SECONDS,
    )


HOST_TARGET = re.compile(r"\b(?:x86_64|i[3-6]86|aarch64|arm64|armv[5-9]\w*|riscv64)"
                         r"(?:-[A-Za-z0-9_]+)*\b", re.IGNORECASE)


def diagnostic(output, directory):
    detail = output.strip()
    for path in (directory, REPO_ROOT):
        detail = detail.replace(str(path), "[path]").replace(path.as_posix(), "[path]")
    return HOST_TARGET.sub("[target]", detail) or "benchmark did not complete"


def workload_file(path, case_id, fixture_source):
    result = read_json(path)
    if (not isinstance(result, dict) or result.get("case_id") != case_id
            or not isinstance(result.get("fixture"), dict) or not result["fixture"]
            or not isinstance(result.get("unit"), str) or not result["unit"]):
        raise ValueError(f"{case_id} returned an invalid workload description.")
    expected_units(result)
    if CASES[case_id] != CPU_TARGET and not result["fixture"].get("id"):
        raise ValueError(f"{case_id} returned no fixture ID.")
    if fixture_source is not None:
        result["fixture"]["source_sha256"] = fixture_source
    return result


def prepared_workload(directory, case_id, fixture_source):
    path = directory / "workload.json"
    try:
        workload = workload_file(path, case_id, fixture_source)
    except (KeyError, TypeError) as error:
        raise ValueError(f"{case_id} returned an incomplete workload description.") from error
    return workload


CASE_ERRORS = (KeyError, OSError, TypeError, ValueError, RuntimeError)


def case_directory(directory, case_id):
    return directory / case_id.replace("/", "-")


def unsuccessful(result, directory):
    return {
        "verdict": "failed" if result.returncode == 3 else "unverified",
        "reason": diagnostic(result.stderr, directory), "exit_code": result.returncode,
    }


@dataclass(frozen=True)
class Reference:
    document: dict | None = None
    digest: str | None = None
    error: str | None = None

    @classmethod
    def load(cls):
        try:
            data = REFERENCE.read_bytes()
            document = parse_json(data, exact=True)
            validate_reference(document, (), CASES, PROTOCOL)
        except FileNotFoundError:
            return cls(error=f"Required approved component reference is unavailable ({REFERENCE.name}).")
        except CASE_ERRORS as error:
            return cls(error=diagnostic(str(error), REFERENCE.parent))
        return cls(document, hashlib.sha256(data).hexdigest())

    def identity(self):
        if self.document is not None:
            return {"id": self.document["id"], "sha256": self.digest}

    def unchanged(self):
        return self.digest is None or sha256(REFERENCE) == self.digest

    def verdict(self, row):
        case_id = row["case_id"]
        row.pop("reference", None)
        if self.error is not None:
            row.update(verdict="unverified", reason=self.error)
        elif self.document is None:
            row.update(verdict="measured", reason="calibration")
        else:
            try:
                if not self.unchanged():
                    raise ValueError("The approved component reference changed.")
                validate_reference_case(self.document, case_id)
                reference_row = self.document["cases"][case_id]
                validate_compatibility(case_id, reference_row, row["inputs"], PROTOCOL)
                verdict, reason = comparison(case_id, reference_row, row["peak"])
            except CASE_ERRORS as error:
                row.update(verdict="unverified", reason=diagnostic(str(error), REFERENCE.parent))
            else:
                row.update(verdict=verdict, reason=reason, reference={
                    **self.identity(), "reference_ns": str(reference_row["reference_ns"]),
                    "lower_percent": str(reference_row["lower_percent"]),
                    "upper_percent": str(reference_row["upper_percent"]),
                })
        return row


def retained_measurement(case_id, prior, *, manifest_path=None, inputs=None):
    retained_inputs = prior.get("inputs")
    if (prior.get("case_id") != case_id or not isinstance(retained_inputs, dict)
            or (inputs is not None and retained_inputs != inputs)
            or retained_inputs.get("protocol") != PROTOCOL
            or prior.get("exit_code") != 0 or prior.get("functional_checks") != "passed"):
        raise ValueError(f"{case_id} has no compatible verified observations.")
    origin = REPO_ROOT / prior["manifest"]
    manifest_path = origin if manifest_path is None else manifest_path
    manifest_bytes = manifest_path.read_bytes()
    if (prior.get("manifest_sha256") is not None
            and hashlib.sha256(manifest_bytes).hexdigest() != prior["manifest_sha256"]):
        raise ValueError(f"{case_id} retained preparation manifest changed.")
    manifest = parse_json(manifest_bytes)
    if (manifest["schema_version"] != 1 or manifest["source"] != prior["source"]
            or manifest["cases"].get(case_id) != retained_inputs):
        raise ValueError(f"{case_id} does not match the retained preparation manifest.")

    directory = case_directory(manifest_path.parent, case_id)
    original_case = case_directory(origin.parent, case_id)
    retained = read_json(directory / "result.json")
    identity = ("case_id", "inputs", "source", "manifest", "manifest_sha256", "measured_workload",
                "measured_workload_sha256", "trace", "trace_sha256", "functional_checks", "exit_code")
    if any(retained.get(field) != prior.get(field) for field in identity):
        raise ValueError(f"{case_id} does not match the retained measurement result.")
    if ((REPO_ROOT / prior["measured_workload"]) != original_case / "measured-workload.json"
            or (REPO_ROOT / prior["trace"]) != original_case / "batches.bin"):
        raise ValueError(f"{case_id} retained files differ from the expected case paths.")
    workload = retained_inputs["workload"]
    fixture_source = workload["fixture"].get("source_sha256") if CASES[case_id] != CPU_TARGET else None
    prepared = manifest["prepared_files"][case_id]
    expected_files = {"workload.json", "program.bin"} if CASES[case_id] == CPU_TARGET else {"workload.json"}
    if prepared.keys() != expected_files or any(sha256(directory / name) != checksum
                                                for name, checksum in prepared.items()):
        raise ValueError(f"{case_id} retained preparation files changed.")
    if (workload_file(directory / "workload.json", case_id, fixture_source) != workload
            or (CASES[case_id] == CPU_TARGET and prepared["program.bin"] != workload["fixture"]["image_sha256"])):
        raise ValueError(f"{case_id} retained prepared workload differs from its capture.")
    path = directory / "measured-workload.json"
    if (sha256(path) != prior["measured_workload_sha256"]
            or workload_file(path, case_id, fixture_source) != workload):
        raise ValueError(f"{case_id} retained workload evidence changed.")
    trace = (directory / "batches.bin").read_bytes()
    if hashlib.sha256(trace).hexdigest() != prior["trace_sha256"]:
        raise ValueError(f"{case_id} retained trace changed.")
    return {**prior, **calculate_peak(trace, expected_units(workload))}


@dataclass
class Prepared:
    directory: Path
    source: dict
    run_directory: Path
    inputs: dict
    binaries: dict
    reference: Reference
    prepared_files: dict
    preparation_errors: dict
    manifest_sha256: str
    training: object = None
    started: set = field(default_factory=set)

    def evidence_inputs(self, case_id):
        return self.inputs[case_id]

    def _inputs_match(self, case_id, directory, binary):
        return (
            source_identity(excluded_dirs=(self.run_directory,)) == self.source
            and sha256(self.directory / "manifest.json") == self.manifest_sha256
            and sha256(binary) == self.inputs[case_id]["artifact"]["sha256"]
            and all(sha256(directory / name) == digest
                    for name, digest in self.prepared_files[case_id].items())
            and self.reference.unchanged()
        )

    def _measure(self, case_id, row, directory):
        inputs = self.evidence_inputs(case_id)
        binary = self.binaries[CASES[case_id]]
        if not self._inputs_match(case_id, directory, binary):
            raise ValueError("Source, prepared component inputs or reference changed before timing.")

        row["started_ns"] = time.perf_counter_ns()
        try:
            env = self.training.environment(case_id, "--measure-peak") if self.training is not None else None
            result = run_binary(binary, "--measure-peak", case_id, directory, env=env)
        finally:
            row["finished_ns"] = time.perf_counter_ns()
        row["exit_code"] = result.returncode
        if result.returncode:
            row.update(unsuccessful(result, directory))
            return
        if not self._inputs_match(case_id, directory, binary):
            raise ValueError("Source, prepared component inputs or reference changed during timing.")
        path = directory / "measured-workload.json"
        trace_path = directory / "batches.bin"
        try:
            workload = inputs["workload"]
            fixture_source = workload["fixture"].get("source_sha256") if CASES[case_id] != CPU_TARGET else None
            if workload_file(path, case_id, fixture_source) != workload:
                raise ValueError("Measured workload differs from the prepared case.")
            trace = trace_path.read_bytes()
            row.update(calculate_peak(trace, expected_units(workload)))
        except (FileNotFoundError, KeyError, TypeError, ValueError) as error:
            row.update(verdict="failed", reason=diagnostic(str(error), directory))
            return
        row.update(trace=locator(trace_path), trace_sha256=hashlib.sha256(trace).hexdigest(),
                   measured_workload=locator(path), measured_workload_sha256=sha256(path),
                   functional_checks="passed")
        self.reference.verdict(row)

    def run_case(self, case_id):
        inputs = self.evidence_inputs(case_id)
        if case_id in self.started:
            raise ValueError(f"{case_id} already has an attempt in this prepared batch.")
        self.started.add(case_id)
        directory = case_directory(self.directory, case_id)
        path = directory / "result.json"
        row = {"case_id": case_id, "inputs": inputs, "source": self.source,
               "manifest": locator(self.directory / "manifest.json"), "manifest_sha256": self.manifest_sha256}
        try:
            if case_id in self.preparation_errors:
                row.update(self.preparation_errors[case_id])
            else:
                self._measure(case_id, row, directory)
        except KeyboardInterrupt:
            row.update(verdict="interrupted", reason="component timing interrupted")
            publish_report(row, path)
            raise
        except subprocess.TimeoutExpired:
            row.update(verdict="unverified", reason="component benchmark timed out")
        except CASE_ERRORS as error:
            row.update(verdict="unverified", reason=diagnostic(str(error), directory))
        publish_report(row, path)
        return row

    def compare_case(self, case_id, prior_evidence):
        if case_id in self.preparation_errors:
            raise ValueError(f"{case_id} could not be prepared for reuse.")
        row = retained_measurement(case_id, prior_evidence, inputs=self.evidence_inputs(case_id))
        row["verified_for"] = self.source
        return self.reference.verdict(row)


def build_environment():
    return {
        "rustc": checked_output(["rustc", "--version"]),
        "cargo": checked_output(["cargo", "--version"]),
        "cargo_profile": "bench",
        "cargo_config_sha256": sha256(REPO_ROOT / ".cargo/config.toml"),
        "local_build_overrides_present": build_overrides_present(),
        "launch_mode": "native benchmark process",
    }


def prepare(directory, cases, *, calibration=False, run_directory=None, training=None):
    """Prepare all available selected targets before launching any timer."""
    cases = tuple(cases)
    if not cases or len(cases) != len(set(cases)) or any(case not in CASES for case in cases):
        raise ValueError("Select known component cases exactly once.")
    if training is not None and not calibration:
        raise ValueError("Component training requires calibration and a dedicated instrumented build.")
    directory = Path(directory).resolve()
    run_directory = directory if run_directory is None else Path(run_directory).resolve()
    if not directory.is_relative_to(run_directory):
        raise ValueError("Component results must belong to the current performance run.")
    directory.mkdir(parents=True, exist_ok=False)
    source = source_identity(excluded_dirs=(run_directory,))
    reference = Reference() if calibration else Reference.load()
    binaries, builds, settings, digests = {}, {}, {}, {}
    target_errors, preparation_errors = {}, {}
    try:
        environment = build_environment()
        if training is None and environment["local_build_overrides_present"]:
            raise ValueError("Component timing requires standard build settings.")
    except CASE_ERRORS as error:
        preparation_errors = dict.fromkeys(cases, {"verdict": "unverified", "reason": diagnostic(str(error), directory)})
    else:
        for key in dict.fromkeys(CASES[case_id] for case_id in cases):
            package, target = key
            try:
                binary, profile, identity = build_target(package, target, training=training)
                build = {**identity, "target": target, "profile": profile}
                if training is None:
                    settings[key] = ordinary_build_settings(build, cargo_profile="bench", features=[])
                else:
                    pgo = identity["pgo"]
                    settings[key] = {"lto": identity["lto"], "pgo": {"mode": pgo["mode"],
                                                                     "settings": pgo["settings"]}}
                builds[key] = build
                digests[key] = None if key == CPU_TARGET else fixture_digest(key)
                binaries[key] = binary
            except CASE_ERRORS as error:
                target_errors[key] = {"verdict": "unverified", "reason": f"Cannot prepare component target {target}: "
                                      f"{diagnostic(str(error), directory)}"}
    runner_sha256 = sha256(Path(__file__))
    inputs, prepared_files = dict.fromkeys(cases), {}
    for case_id in cases:
        key = CASES[case_id]
        location = case_directory(directory, case_id)
        location.mkdir()
        if case_id in preparation_errors:
            continue
        if key in target_errors:
            preparation_errors[case_id] = target_errors[key]
            continue
        try:
            env = training.environment(case_id, "--prepare-peak") if training is not None else None
            result = run_binary(binaries[key], "--prepare-peak", case_id, location, env=env)
        except (OSError, subprocess.TimeoutExpired) as error:
            preparation_errors[case_id] = {"verdict": "unverified", "reason": diagnostic(str(error), location)}
            continue
        if result.returncode:
            preparation_errors[case_id] = unsuccessful(result, location)
            continue
        try:
            workload = prepared_workload(location, case_id, digests[key])
            files = {"workload.json": sha256(location / "workload.json")}
            if key == CPU_TARGET:
                image_sha256 = sha256(location / "program.bin")
                if image_sha256 != workload["fixture"].get("image_sha256"):
                    raise ValueError("Prepared CPU guest image differs from the workload manifest.")
                files["program.bin"] = image_sha256
        except (FileNotFoundError, ValueError) as error:
            preparation_errors[case_id] = {"verdict": "failed", "reason": diagnostic(str(error), location)}
            continue
        except OSError as error:
            preparation_errors[case_id] = {"verdict": "unverified", "reason": diagnostic(str(error), location)}
            continue
        build = builds[key]
        inputs[case_id] = {
            "workload": workload, "environment": {**environment, "profile": build["profile"], **settings[key]},
            "protocol": dict(PROTOCOL), "artifact": build, "runner_sha256": runner_sha256,
        }
        prepared_files[case_id] = files
    if source_identity(excluded_dirs=(run_directory,)) != source:
        raise ValueError("Checkout changed during component preparation.")
    manifest = directory / "manifest.json"
    publish_report({
        "schema_version": 1, "source": source, "cases": inputs, "calibration": calibration,
        "prepared_files": prepared_files, "preparation_errors": preparation_errors,
        "reference": reference.identity(),
    }, manifest)
    return Prepared(directory, source, run_directory, inputs, binaries, reference, prepared_files,
                    preparation_errors, sha256(manifest), training=training)


def compare_run(run_directory):
    """Apply the current reference to retained observations without running workloads."""
    run_directory = Path(run_directory).resolve()
    if run_directory.name == "component" and (run_directory.parent / "performance.json").is_file():
        run_directory = run_directory.parent
    direct = run_directory / "manifest.json"
    manifest = direct if direct.is_file() else run_directory / "component/manifest.json"
    captured = read_json(manifest)
    cases = captured["cases"]
    if (captured["schema_version"] != 1 or not isinstance(cases, dict)
            or not cases or cases.keys() - CASES.keys()):
        raise ValueError("The run does not contain a valid component preparation manifest.")
    rows = {}
    if manifest != direct:
        report = read_json(run_directory / "performance.json")
        if report["status"] == "invalid":
            raise ValueError("The performance run was invalidated.")
        selected = [entry["id"] for entry in report["selection"] if entry["backend"] == "component"]
        if selected != list(cases):
            raise ValueError("The run selection differs from the component preparation manifest.")
        selected_rows = [entry for entry in report["cases"] if entry["backend"] == "component"]
        if [entry["id"] for entry in selected_rows] != selected:
            raise ValueError("The run report lacks the complete component selection.")
        rows = {entry["id"]: entry for entry in selected_rows}
    reference = Reference.load()
    results = []
    for case_id, inputs in cases.items():
        status = "unverified"
        try:
            if manifest == direct:
                prior = read_json(case_directory(run_directory, case_id) / "result.json")
                evidence_manifest = manifest
            else:
                entry = rows[case_id]
                prior = entry.get("result")
                evidence_manifest = None if entry.get("origin") == "reused" else manifest
                if not isinstance(prior, dict):
                    status = "failed" if entry["status"] == "failed" else "unverified"
                    raise ValueError(entry.get("reason", f"{case_id} has no retained measurement result."))
            if prior.get("inputs") != inputs:
                raise ValueError(f"{case_id} does not match the run's component preparation inputs.")
            previous_status = prior.get("verdict")
            if manifest != direct and previous_status != entry["status"]:
                raise ValueError(f"{case_id} does not match the run's recorded verdict.")
            if prior.get("functional_checks") != "passed" and previous_status in {"failed", "incorrect", "unverified"}:
                status = "unverified" if previous_status == "unverified" else "failed"
                raise ValueError(prior["reason"])
            result = reference.verdict(retained_measurement(case_id, prior, manifest_path=evidence_manifest,
                                                            inputs=inputs))
        except CASE_ERRORS as error:
            result = {"case_id": case_id, "verdict": status, "reason": diagnostic(str(error), run_directory)}
        results.append(result)
    return {"schema_version": 1, "status": "passed" if all(row["verdict"] == "passed" for row in results) else "failed",
            "cases": results}

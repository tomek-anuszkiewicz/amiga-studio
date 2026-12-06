"""Prepare and measure the final component performance workloads."""

from dataclasses import dataclass, field
import hashlib
from pathlib import Path
import re
import struct
import subprocess
import time

from component_performance import (
    CASES, CPU_TARGET, build_overrides_present, build_target, checked_output, fixture_digest, sha256, write_json,
)
from component_performance_compare import read_json
from component_performance_final_compare import comparison, validate_compatibility, validate_reference
from fps.execution import source_identity
from repository import REPO_ROOT

REFERENCE = REPO_ROOT / "benchmarks/component_performance_final_reference.json"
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


def run_binary(binary, operation, case_id, directory):
    return subprocess.run(
        [str(binary), operation, case_id, str(directory)], cwd=REPO_ROOT, capture_output=True,
        text=True, encoding="utf-8", errors="replace", timeout=BENCHMARK_TIMEOUT_SECONDS,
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


@dataclass
class Prepared:
    directory: Path
    source: dict
    run_directory: Path
    inputs: dict
    binaries: dict
    reference: dict | None
    reference_sha256: str | None
    fixture_sources: dict
    prepared_files: dict
    started: set = field(default_factory=set)

    def evidence_inputs(self, case_id):
        return self.inputs[case_id]

    def _verdict(self, case_id, row):
        if self.reference is None:
            row.update(verdict="measured", reason="calibration")
        else:
            reference_row = self.reference["cases"][case_id]
            verdict, reason = comparison(case_id, reference_row, row["peak"])
            row.update(verdict=verdict, reason=reason, reference={
                "id": self.reference["id"], "sha256": self.reference_sha256,
                "reference_ns": str(reference_row["reference_ns"]),
                "lower_percent": str(reference_row["lower_percent"]),
                "upper_percent": str(reference_row["upper_percent"]),
            })
        return row

    def _inputs_match(self, case_id, directory, binary):
        return (
            source_identity(excluded_dirs=(self.run_directory,)) == self.source
            and sha256(binary) == self.inputs[case_id]["artifact"]["sha256"]
            and all(sha256(directory / name) == digest
                    for name, digest in self.prepared_files[case_id].items())
            and (self.reference is None or sha256(REFERENCE) == self.reference_sha256)
        )

    def _measure(self, case_id, row):
        inputs = self.evidence_inputs(case_id)
        directory = self.directory / case_id.replace("/", "-")
        binary = self.binaries[CASES[case_id]]
        if not self._inputs_match(case_id, directory, binary):
            raise ValueError("Source, prepared component inputs or reference changed before timing.")

        row["started_ns"] = time.perf_counter_ns()
        try:
            result = run_binary(binary, "--measure-final", case_id, directory)
        finally:
            row["finished_ns"] = time.perf_counter_ns()
        row["exit_code"] = result.returncode
        if result.returncode:
            row.update(verdict="incorrect" if result.returncode == 3 else "unverified",
                       reason=diagnostic(result.stderr, directory))
            return row
        if not self._inputs_match(case_id, directory, binary):
            raise ValueError("Source, prepared component inputs or reference changed during timing.")
        path = directory / "measured-workload.json"
        if workload_file(path, case_id, self.fixture_sources[case_id]) != inputs["workload"]:
            raise ValueError("Measured workload differs from the prepared case.")
        trace_path = directory / "batches.bin"
        trace = trace_path.read_bytes()
        row.update(calculate_peak(trace, expected_units(inputs["workload"])))
        row.update(trace=locator(trace_path), trace_sha256=hashlib.sha256(trace).hexdigest(),
                   measured_workload=locator(path), measured_workload_sha256=sha256(path),
                   functional_checks="passed")
        return self._verdict(case_id, row)

    def run_case(self, case_id):
        inputs = self.evidence_inputs(case_id)
        if case_id in self.started:
            raise ValueError(f"{case_id} already has an attempt in this prepared batch.")
        self.started.add(case_id)
        directory = self.directory / case_id.replace("/", "-")
        row = {"case_id": case_id, "inputs": inputs, "source": self.source,
               "manifest": locator(self.directory / "manifest.json")}
        try:
            self._measure(case_id, row)
        except KeyboardInterrupt:
            row.update(verdict="interrupted", reason="component timing interrupted")
            write_json(directory / "result.json", row)
            raise
        except subprocess.TimeoutExpired:
            row.update(verdict="unverified", reason="component benchmark timed out")
        except (KeyError, OSError, TypeError, ValueError, RuntimeError) as error:
            row.update(verdict="unverified", reason=diagnostic(str(error), directory))
        write_json(directory / "result.json", row)
        return row

    def compare_case(self, case_id, prior_evidence):
        inputs = self.evidence_inputs(case_id)
        if (prior_evidence.get("case_id") != case_id or prior_evidence.get("inputs") != inputs
                or prior_evidence.get("exit_code") != 0
                or prior_evidence.get("functional_checks") != "passed"):
            raise ValueError(f"{case_id} has no compatible verified observations.")
        manifest_path = REPO_ROOT / prior_evidence["manifest"]
        manifest = read_json(manifest_path)
        if (manifest["source"] != prior_evidence["source"]
                or manifest["cases"].get(case_id) != inputs):
            raise ValueError(f"{case_id} does not match the retained preparation manifest.")
        row = dict(prior_evidence)
        row.pop("reference", None)
        directory = manifest_path.parent / case_id.replace("/", "-")
        retained = read_json(directory / "result.json")
        identity_fields = ("case_id", "inputs", "source", "measured_workload", "measured_workload_sha256",
                           "trace", "trace_sha256", "functional_checks", "exit_code")
        if any(retained.get(field) != row[field] for field in identity_fields):
            raise ValueError(f"{case_id} does not match the retained measurement result.")
        workload = REPO_ROOT / row["measured_workload"]
        trace_path = REPO_ROOT / row["trace"]
        if workload != directory / "measured-workload.json" or trace_path != directory / "batches.bin":
            raise ValueError(f"{case_id} retained files differ from the expected case paths.")
        if (sha256(workload) != row["measured_workload_sha256"]
                or workload_file(workload, case_id, self.fixture_sources[case_id]) != inputs["workload"]):
            raise ValueError(f"{case_id} retained workload evidence changed.")
        trace = trace_path.read_bytes()
        if hashlib.sha256(trace).hexdigest() != row["trace_sha256"]:
            raise ValueError(f"{case_id} retained trace changed.")
        row.update(calculate_peak(trace, expected_units(inputs["workload"])), verified_for=self.source)
        if self.reference is not None and sha256(REFERENCE) != self.reference_sha256:
            raise ValueError("Final component reference changed after preparation.")
        return self._verdict(case_id, row)


def prepare(directory, cases, *, calibration=False, run_directory=None):
    """Build and check each requested workload before launching any timer."""
    cases = tuple(cases)
    if not cases or len(cases) != len(set(cases)) or any(case not in CASES for case in cases):
        raise ValueError("Select known component cases exactly once.")
    reference = reference_sha256 = None
    if not calibration:
        if not REFERENCE.is_file():
            raise ValueError("Approved final component reference is unavailable.")
        reference_sha256 = sha256(REFERENCE)
        reference = read_json(REFERENCE)
        validate_reference(reference, cases, CASES, PROTOCOL)
    directory = Path(directory).resolve()
    run_directory = directory if run_directory is None else Path(run_directory).resolve()
    if not directory.is_relative_to(run_directory):
        raise ValueError("Component results must belong to the current performance run.")
    directory.mkdir(parents=True, exist_ok=False)
    source = source_identity(excluded_dirs=(run_directory,))
    environment = {
        "rustc": checked_output(["rustc", "--version"]),
        "cargo": checked_output(["cargo", "--version"]),
        "cargo_profile": "bench",
        "cargo_config_sha256": sha256(REPO_ROOT / ".cargo/config.toml"),
        "local_build_overrides_present": build_overrides_present(),
        "launch_mode": "native benchmark process",
    }
    if not calibration and environment["local_build_overrides_present"]:
        raise ValueError("Final component acceptance requires standard build settings.")
    cargo_lock = sha256(REPO_ROOT / "Cargo.lock")
    binaries, builds, digests = {}, {}, {}
    for package, target in dict.fromkeys(CASES[case_id] for case_id in cases):
        key = (package, target)
        try:
            binary, profile = build_target(*key)
        except (OSError, ValueError) as error:
            raise ValueError(f"Cannot prepare component target {target}: "
                             f"{diagnostic(str(error), directory)}") from None
        binaries[key] = binary
        builds[key] = {"target": target, "sha256": sha256(binary), "profile": profile,
                       "cargo_lock_sha256": cargo_lock}
        digests[key] = None if key == CPU_TARGET else fixture_digest(key)
    runner_sha256 = sha256(Path(__file__))
    inputs, prepared_files = {}, {}
    for case_id in cases:
        key = CASES[case_id]
        location = directory / case_id.replace("/", "-")
        location.mkdir()
        try:
            result = run_binary(binaries[key], "--prepare-final", case_id, location)
        except subprocess.TimeoutExpired as error:
            raise ValueError(f"Component preparation timed out for {case_id}.") from error
        if result.returncode:
            raise ValueError(f"Cannot prepare {case_id}: {diagnostic(result.stderr, location)}")
        workload = prepared_workload(location, case_id, digests[key])
        build = builds[key]
        inputs[case_id] = {
            "workload": workload, "environment": {**environment, "profile": build["profile"]},
            "protocol": dict(PROTOCOL), "artifact": build, "runner_sha256": runner_sha256,
        }
        prepared_files[case_id] = {"workload.json": sha256(location / "workload.json")}
        if key == CPU_TARGET:
            image_sha256 = sha256(location / "program.bin")
            if image_sha256 != workload["fixture"].get("image_sha256"):
                raise ValueError("Prepared CPU guest image differs from the workload manifest.")
            prepared_files[case_id]["program.bin"] = image_sha256
        if reference is not None:
            validate_compatibility(case_id, reference["cases"][case_id], inputs[case_id])
    if (source_identity(excluded_dirs=(run_directory,)) != source
            or (reference is not None and sha256(REFERENCE) != reference_sha256)):
        raise ValueError("Checkout or reference changed during component preparation.")
    write_json(directory / "manifest.json", {
        "schema_version": 1, "source": source, "cases": inputs, "calibration": calibration,
        "prepared_files": prepared_files,
        "reference": {"id": reference["id"], "sha256": reference_sha256} if reference else None,
    })
    return Prepared(directory, source, run_directory, inputs, binaries, reference, reference_sha256,
                    {case_id: digests[CASES[case_id]] for case_id in cases}, prepared_files)

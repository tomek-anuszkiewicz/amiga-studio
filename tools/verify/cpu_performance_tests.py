"""Measure the M68000 CPU performance test catalog and analyze stored runs."""

import hashlib
import json
import os
import subprocess
import sys
import threading
import time
from collections import Counter
from datetime import datetime, timezone
from pathlib import Path

import psutil

from benchmark_anomalies import (compare_a7, compare_baseline, compare_related, csv_bytes,
                                  load_snapshot, publish_current, publish_reports, report_lines,
                                  snapshot_from_run, write_snapshot)
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.artifacts.verification_case_report import run_reported
from tools.repository import REPO_ROOT

CASES = REPO_ROOT / "benchmarks/m68k"
RESULTS = REPO_ROOT / "benchmarks/results"
BASELINE = REPO_ROOT / "benchmarks/m68k_benchmark_baseline.json"
CURRENT = REPO_ROOT / "benchmarks/m68k_benchmark_current.json"
LOAD_LIMIT_PERCENT = 20.0
SAMPLE_SECONDS = 0.02


def catalog():
    cases = {}
    for path in sorted(CASES.glob("*/*/case.json")):
        case_id = "/".join(path.relative_to(CASES).parts[:2])
        config = json.loads(path.read_text(encoding="utf-8"))
        cases[case_id] = config
    return cases


def select_cases(cases, selector=None):
    if selector is None:
        return list(cases)
    kind, value = selector
    if kind == "case":
        selected = [value] if value in cases else []
    elif kind == "cases":
        selected = [line.strip() for line in Path(value).read_text(encoding="utf-8").splitlines()
                    if line.strip()]
        if len(selected) != len(set(selected)) or any(case_id not in cases for case_id in selected):
            raise ValueError("case list contains a duplicate or unknown case")
    elif kind == "mnemonic":
        selected = [case_id for case_id in cases
                    if case_id.split("/")[1].split("_")[0].upper() == value.upper()]
    elif kind == "opcode":
        if len(value) != 4:
            raise ValueError("opcode must be four hexadecimal digits")
        try:
            int(value, 16)
        except ValueError as error:
            raise ValueError("opcode must be four hexadecimal digits") from error
        selected = [case_id for case_id, config in cases.items()
                    if config["target_primary_opcode"].upper() == value.upper()]
    else:
        raise ValueError(f"unknown selector: {kind}")
    if not selected:
        raise ValueError(f"no benchmark cases match {kind} {value}")
    return selected


def executable(archive=None):
    command = ["cargo", "bench", "-p", "cpu_tests", "--bench", "bench_instructions",
               "--no-run", "--message-format=json-render-diagnostics"]
    result = subprocess.run(command, cwd=REPO_ROOT, capture_output=True, text=True,
                            encoding="utf-8", errors="replace")
    if archive:
        build = archive.attachment("benchmark-build.log")
        if build:
            try:
                build.write_text(result.stdout + result.stderr, encoding="utf-8")
                archive.event("build_log", artifact=archive.link(build))
            except OSError as error:
                archive.record_error(error)
    result.check_returncode()
    binary = None
    for line in result.stdout.splitlines():
        message = json.loads(line)
        target = message.get("target", {})
        if message.get("reason") == "compiler-artifact" and target.get("name") == "bench_instructions":
            binary = message.get("executable")
    if not binary:
        raise ValueError("Cargo did not report the benchmark executable")
    return binary


def cpu_load(process, stop, active, active_series, samples):
    """Sample total busy time on the benchmark core less this process's CPU time."""
    child = psutil.Process(process.pid)
    try:
        previous_cores = psutil.cpu_times(True)
        previous_child = child.cpu_times()
        while not stop.wait(SAMPLE_SECONDS):
            if not active.is_set():
                previous_cores = psutil.cpu_times(True)
                previous_child = child.cpu_times()
                continue
            current_cores = psutil.cpu_times(True)
            current_child = child.cpu_times()
            child_busy = ((current_child.user + current_child.system)
                          - (previous_child.user + previous_child.system))
            for core, (previous_core, current_core) in enumerate(zip(previous_cores, current_cores)):
                total = sum(current_core) - sum(previous_core)
                idle = current_core.idle - previous_core.idle
                if total > 0:
                    samples.append({"series": active_series[0], "core": core, "busy_seconds": total - idle,
                                    "elapsed_seconds": total, "child_busy_seconds": child_busy,
                                    "core_count": len(current_cores)})
            previous_cores, previous_child = current_cores, current_child
    except (psutil.NoSuchProcess, psutil.AccessDenied, IndexError) as error:
        samples.append({"error": str(error)})


def attempt(binary, case_id, duration_ms, series, directory):
    directory.mkdir(parents=True)
    report_path = directory / "report.json"
    command = [binary, "--measure-case", case_id, str(duration_ms), str(series), str(report_path)]
    stop = threading.Event()
    active = threading.Event()
    active_series = [0]
    samples = []
    output_lines = []
    finished_series = 0
    core = None
    affinity_seen = False
    started = time.perf_counter()
    environment = {**os.environ, "AMIGA_BENCH_LOAD_MONITOR": "1"}
    with subprocess.Popen(command, cwd=REPO_ROOT, env=environment, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace") as process:
        monitor = threading.Thread(target=cpu_load,
                                   args=(process, stop, active, active_series, samples), daemon=True)
        monitor.start()
        try:
            for line in process.stdout:
                message = line.strip()
                marker, _, detail = message.partition(" ")
                if marker == "AFFINITY_CORE":
                    # The pinned core is an input to sampling, never a report field.
                    try:
                        core = None if affinity_seen or active_series[0] else int(detail)
                    except ValueError:
                        core = None
                    affinity_seen = True
                elif message == "SERIES_BEGIN":
                    active_series[0] += 1
                    active.set()
                elif message == "SERIES_END":
                    active.clear()
                    finished_series += 1
                else:
                    output_lines.append(line)
            stderr = process.stderr.read()
            process.wait()
            elapsed = time.perf_counter() - started
        except KeyboardInterrupt:
            process.terminate()
            raise
        finally:
            stop.set()
            monitor.join()
    output = ("".join(output_lines) + stderr).replace(str(REPO_ROOT), "<repo_path>")
    (directory / "execution.txt").write_bytes(output.encode("utf-8"))
    # Windows requires pinning. An absent core cannot establish an undisturbed series.
    affinity_available = core is not None or sys.platform != "win32"
    selected = [sample for sample in samples if "core" in sample and
                affinity_available and (core is None or sample["core"] == core)]
    load_samples = []
    for series_number in range(1, active_series[0] + 1):
        series_samples = [sample for sample in selected if sample["series"] == series_number]
        total = sum(sample["elapsed_seconds"] for sample in series_samples)
        external = sum(sample["busy_seconds"] - sample["child_busy_seconds"] /
                       (sample["core_count"] if core is None else 1) for sample in series_samples)
        load_samples.append({"series": series_number, "intervals": len(series_samples),
                             "external_busy_percent": max(0.0, min(100.0, 100.0 * external / total))
                             if total else None})
    observed = max((row["external_busy_percent"] for row in load_samples
                    if row["external_busy_percent"] is not None), default=None)
    disturbed = load_disturbed(load_samples, series)
    load_samples += [sample for sample in samples if "error" in sample]
    return {"report": str(report_path.relative_to(directory.parents[2])).replace("\\", "/"),
            "exit_code": process.returncode, "outer_seconds": elapsed,
            "series_begun": active_series[0], "series_ended": finished_series, "load_samples": load_samples,
            "external_busy_percent": observed, "disturbed": disturbed,
            "error": stderr.strip().replace(str(REPO_ROOT), "<repo_path>") if process.returncode else None}


def load_disturbed(load_samples, series):
    values = [sample["external_busy_percent"] for sample in load_samples if "series" in sample]
    return len(values) != series or any(value is None or value > LOAD_LIMIT_PERCENT for value in values)


def fingerprint(report):
    keys = ("case_id", "case_config", "benchmark_config", "assembler_sha256",
            "source_sha256", "assembly_source_sha256", "image_sha256")
    data = {key: report[key] for key in keys}
    return hashlib.sha256(json.dumps(data, sort_keys=True).encode()).hexdigest()


def write_json(path, data):
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_bytes((json.dumps(data, indent=2, ensure_ascii=False) + "\n").encode("utf-8"))
    temporary.replace(path)


def archive_attempt(archive, directory, case_id, ordinal, record):
    name = case_id.replace("/", "__") + f"-attempt-{ordinal}"
    execution = archive.copy(directory / "execution.txt", name + "-execution.txt")
    source = directory / "report.json"
    native = archive.copy(source, name + "-native.json") if source.is_file() else None
    if native is not None:
        try:
            metrics = json.loads(native.read_text(encoding="utf-8"))
            samples = [sample for result in metrics["results"] for sample in result["samples"]]
            archive.event("native_measurement", suite="bench_instructions", id=case_id, attempt=ordinal,
                          artifact=archive.link(native), metric="ns per target",
                          series=record["series_ended"], samples=samples)
        except (OSError, ValueError, KeyError, TypeError) as error:
            archive.record_error(error)
    archive.event("case_finished", suite="bench_instructions", id=case_id, attempt=ordinal,
                  outcome="failed" if record["exit_code"] else "passed", exit_code=record["exit_code"],
                  seconds=record["outer_seconds"], disturbed=record["disturbed"],
                  reason="external load or unavailable samples" if record["disturbed"] else None,
                  detail=record["error"], stack=None, artifact=archive.link(execution))


def measure(selector=None, duration_ms=None, series=None, archive=None):
    if archive:
        archive.phase("case selection", selector=selector, duration_ms=duration_ms, series=series)
    cases = catalog()
    selected = select_cases(cases, selector)
    shared = json.loads((CASES / "config.json").read_text(encoding="utf-8"))
    duration_ms = shared["target_series_ms"] if duration_ms is None else duration_ms
    series = shared["series"] if series is None else series
    if duration_ms <= 0 or series <= 0:
        raise ValueError("duration-ms and series must be positive")
    if archive:
        for case_id in selected:
            archive.event("case_selected", suite="bench_instructions", id=case_id, attempt=1)
        archive.phase("build")
    binary = executable(archive)
    run_id = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    run_dir = RESULTS / run_id
    run_dir.mkdir(parents=True, exist_ok=False)
    manifest = {"schema_version": 2, "kind": "cpu_performance_tests", "run_id": run_id,
                "status": "incomplete", "selected_cases": selected, "selector": selector,
                "full_catalog": selector is None, "settings": {"duration_ms": duration_ms,
                "series": series, "load_limit_percent": LOAD_LIMIT_PERCENT,
                "load_sample_seconds": SAMPLE_SECONDS}, "cases": {}}
    write_json(run_dir / "manifest.json", manifest)
    if archive:
        archive.phase("measurement", native_run_id=run_id, duration_ms=duration_ms, series=series)
    completed = started = entered_cases = 0
    try:
        for case_id in selected:
            entered_cases += 1
            print(f"[RUN] {case_id}", flush=True)
            attempts = []
            for index in range(2):
                directory = run_dir / "attempts" / case_id.replace("/", "__") / str(index + 1)
                ordinal = index + 1
                started += 1
                if archive:
                    archive.event("case_started", suite="bench_instructions", id=case_id, attempt=ordinal,
                                  executable=binary)
                record = attempt(binary, case_id, duration_ms, series, directory)
                attempts.append(record)
                completed += 1
                if archive:
                    archive_attempt(archive, directory, case_id, ordinal, record)
                if record["exit_code"] or not record["disturbed"]:
                    break
            chosen = attempts[-1]
            manifest["cases"][case_id] = {"attempts": attempts,
                                          "selected_attempt": len(attempts) - 1,
                                          "status": "failed" if chosen["exit_code"] else "measured",
                                          "disturbed": chosen["disturbed"]}
            write_json(run_dir / "manifest.json", manifest)
        manifest["status"] = "complete"
        write_json(run_dir / "manifest.json", manifest)
    finally:
        if archive:
            archived_manifest = archive.copy(run_dir / "manifest.json", "manifest.json")
            archive.event("native_manifest", artifact=archive.link(archived_manifest))
            archive.event("counts", selected=len(selected), started=started, completed=completed,
                          aborted=started - completed, never_started=len(selected) - entered_cases)
        if manifest["status"] == "complete":
            if archive:
                archive.phase("analysis")
            analyze(run_dir)
    print(f"Run directory: {run_dir}")
    return 1 if any(row["status"] == "failed" for row in manifest["cases"].values()) else 0


def previous_runs(run_dir, current):
    host = current.get("host")
    if not host:
        return []
    matches = []
    for path in sorted(RESULTS.glob("*/manifest.json"), reverse=True):
        if path.parent >= run_dir:
            continue
        manifest = json.loads(path.read_text(encoding="utf-8"))
        if manifest.get("status") == "complete" and manifest.get("full_catalog"):
            if manifest.get("host") == host and manifest.get("settings") == current["settings"]:
                matches.append((path.parent, manifest))
    return matches


def case_host_settings(report):
    keys = ("host_os", "host_arch", "affinity_core", "priority_class")
    if report.get("host_os") and report.get("host_arch") and all(key in report for key in keys):
        return tuple(report[key] for key in keys)
    return None


def analyze(run_dir):
    run_dir = Path(run_dir).resolve()
    manifest = json.loads((run_dir / "manifest.json").read_text(encoding="utf-8"))
    if manifest["status"] != "complete":
        raise ValueError("cannot analyze an incomplete run")
    candidates = previous_runs(run_dir, manifest)
    baseline_host = manifest.get("host")
    rows, comparisons = [], []
    anomalies = {"series_spread": [], "load_disturbances": [], "failures": []}
    for case_id in manifest["selected_cases"]:
        case = manifest["cases"][case_id]
        if case["status"] == "failed":
            anomalies["failures"].append({"case_id": case_id, "finding": "measured execution failed"})
            comparisons.append({"case_id": case_id, "status": "current measurement failed"})
            continue
        chosen = case["attempts"][case.get("selected_attempt", len(case["attempts"]) - 1)]
        report = json.loads((run_dir / chosen["report"]).read_text(encoding="utf-8"))
        host_settings = case_host_settings(report)
        if host_settings is None:
            baseline_host = None
        result = report["results"][0]
        disturbed = load_disturbed(chosen["load_samples"], manifest["settings"]["series"])
        row = {"case_id": case_id, "ns_per_target": result["min_ns_per_target"],
               "target_count": result["target_instructions_per_run"],
               "cpu_clocks": result["clocks_per_run"], "fingerprint": fingerprint(report),
               "disturbed": disturbed, "series": result["samples"]}
        rows.append(row)
        if disturbed:
            anomalies["load_disturbances"].append({"case_id": case_id,
                                                    "finding": "persistent external CPU load"})
        anomalies["series_spread"].append({"case_id": case_id,
                                           "range_pct": result["range_pct"]})
        comparison = {"case_id": case_id,
                      "status": ("no compatible earlier full run" if manifest.get("host") and host_settings
                                 else "host equivalence unavailable")}
        for previous_dir, previous in candidates if host_settings else ():
            old_case = previous["cases"].get(case_id)
            if not old_case or old_case["status"] != "measured":
                comparison["status"] = "missing previous case"
                continue
            old_attempt = old_case["attempts"][old_case.get("selected_attempt", len(old_case["attempts"]) - 1)]
            old_path = previous_dir / old_attempt["report"]
            if not old_path.is_file():
                comparison["status"] = "previous case report is missing"
                continue
            old_report = json.loads(old_path.read_text(encoding="utf-8"))
            old_host_settings = case_host_settings(old_report)
            if old_host_settings is None:
                comparison["status"] = "host equivalence unavailable"
                continue
            old_result = old_report["results"][0]
            compatible = (fingerprint(old_report) == row["fingerprint"] and
                          old_result["target_instructions_per_run"] == row["target_count"] and
                          old_result["clocks_per_run"] == row["cpu_clocks"] and
                          old_host_settings == host_settings)
            if not compatible:
                comparison["status"] = "incompatible workload or host settings"
                continue
            delta = 100 * (row["ns_per_target"] / old_result["min_ns_per_target"] - 1)
            comparison = {"case_id": case_id, "status": "compatible", "previous_run": previous_dir.name,
                          "previous_ns_per_target": old_result["min_ns_per_target"],
                          "current_ns_per_target": row["ns_per_target"], "change_percent": delta}
            break
        comparisons.append(comparison)
    write_json(run_dir / "aggregate.json", {"rows": rows, "failures": [case_id for case_id, case
               in manifest["cases"].items() if case["status"] == "failed"]})
    write_json(run_dir / "anomalies.json", anomalies)
    write_json(run_dir / "comparison.json", {"cases": comparisons})
    aggregate_csv_path = run_dir / "aggregate.csv"
    with aggregate_csv_path.open("w", newline="", encoding="utf-8") as target:
        fields = ("case_id", "ns_per_target", "target_count", "cpu_clocks", "fingerprint", "disturbed")
        target.write(",".join(fields) + "\n")
        for row in rows:
            target.write(",".join(str(row[field]) for field in fields) + "\n")
    snapshot = snapshot_from_run(manifest, rows, aggregate_csv_path.read_bytes(),
                                 (run_dir / "manifest.json").read_bytes())
    baseline_comparison = compare_baseline(load_snapshot(BASELINE),
                                           dict(snapshot, host=baseline_host),
                                           None if manifest["full_catalog"] else
                                           manifest["selected_cases"])
    related = compare_related(rows, CASES)
    a7 = compare_a7(rows, CASES)
    write_json(run_dir / "baseline_comparison.json", baseline_comparison)
    write_json(run_dir / "cross_case_anomalies.json", related)
    write_json(run_dir / "a7_comparison.json", a7)
    statuses = Counter(row["status"] for row in comparisons)
    spreads = [row["range_pct"] for row in anomalies["series_spread"]]
    anomaly_lines = ["## Current-run anomalies", "",
                     f"Failed cases: {len(anomalies['failures'])}",
                     f"Persistent host-load disturbances: {len(anomalies['load_disturbances'])}",
                     f"Largest observed series spread: {max(spreads):.2f}%" if spreads else
                     "Series spread: no successful cases", ""]
    anomaly_lines.extend(f"- {row['case_id']}: {row['finding']}" for category in
                         ("failures", "load_disturbances") for row in anomalies[category])
    lines = ["# M68000 Benchmark Run", "", f"Run: `{manifest['run_id']}`", "",
             f"Measured cases: {len(rows)} of {len(manifest['selected_cases'])}",
             f"Series: {manifest['settings']['series']}; duration: "
             f"{manifest['settings']['duration_ms']} ms of timed execution per series", "",
             *anomaly_lines]
    lines.extend(["", "## Previous-run comparison", ""])
    lines.extend(f"- {status}: {count}" for status, count in sorted(statuses.items()))
    lines.extend(["", "Raw per-case timing changes and compatibility reasons are in `comparison.json`.",
                  "Series spread values are in `anomalies.json`; no spread threshold is applied.", ""])
    lines.extend(report_lines(baseline_comparison, related, a7, anomalies))
    shared = json.loads((CASES / "config.json").read_text(encoding="utf-8"))
    publishable = (manifest["full_catalog"] and not anomalies["failures"] and
                   set(manifest["selected_cases"]) == set(catalog()) and
                   len(rows) == len(manifest["selected_cases"]) and
                   manifest["settings"]["duration_ms"] == shared["target_series_ms"] and
                   manifest["settings"]["series"] == shared["series"])
    if publishable:
        updated = publish_current(CURRENT, snapshot, aggregate_csv_path.read_bytes())
        if updated:
            publish_reports(CURRENT.parent, manifest["run_id"], anomalies,
                            baseline_comparison, related, a7)
        lines.extend(["", f"Current snapshot: {'updated' if updated else 'kept a newer full run'}."])
    else:
        lines.extend(["", "Current snapshot: unchanged (this is not a successful default full-catalog run)."])
    (run_dir / "report.md").write_bytes("\n".join(lines).encode("utf-8"))
    print(f"Analyzed {len(rows)} measured cases; "
          f"{len(anomalies['load_disturbances']) + len(anomalies['failures'])} anomaly findings; "
          f"compatible comparisons: {sum(row['status'] == 'compatible' for row in comparisons)}")


def refresh_current(run_dir):
    """Replace matching current cases with a completed default-setting filtered run."""
    run_dir = Path(run_dir).resolve()
    manifest_path = run_dir / "manifest.json"
    manifest_bytes = manifest_path.read_bytes()
    manifest = json.loads(manifest_bytes)
    if manifest["status"] != "complete" or manifest["full_catalog"]:
        raise ValueError("refresh requires a completed filtered run")
    current = load_snapshot(CURRENT)
    if not manifest.get("host") or not current.get("host"):
        raise ValueError("refresh run requires established host equivalence")
    if manifest["host"] != current["host"] or manifest["settings"] != current["settings"]:
        raise ValueError("refresh run has incompatible host or settings")
    if not manifest["selected_cases"] or any(
            manifest["cases"][case_id]["status"] != "measured" or
            manifest["cases"][case_id]["disturbed"]
            for case_id in manifest["selected_cases"]):
        raise ValueError("refresh requires successful undisturbed cases")
    aggregate_csv = (run_dir / "aggregate.csv").read_bytes()
    run_rows = json.loads((run_dir / "aggregate.json").read_text(encoding="utf-8"))["rows"]
    measured = snapshot_from_run(manifest, run_rows, aggregate_csv, manifest_bytes)
    replacements = {row["case_id"]: row for row in measured["rows"]}
    if set(replacements) != set(manifest["selected_cases"]):
        raise ValueError("refresh aggregate differs from selected cases")
    old = {row["case_id"]: row for row in current["rows"]}
    sources = dict(current.get("case_sources", {}))
    for case_id, row in replacements.items():
        previous = old.get(case_id)
        if previous is None or any(previous[field] != row[field] for field in
                                   ("fingerprint", "target_count", "cpu_clocks")):
            raise ValueError(f"refresh workload differs from current: {case_id}")
        if manifest["run_id"] <= sources.get(case_id, current["source_run"]):
            raise ValueError(f"refresh run is not newer for {case_id}")
        sources[case_id] = manifest["run_id"]
    merged_rows = [replacements.get(row["case_id"], row) for row in current["rows"]]
    merged_csv = csv_bytes(merged_rows)
    merged = dict(current, rows=merged_rows, case_sources=dict(sorted(sources.items())),
                  aggregate_csv_sha256=hashlib.sha256(merged_csv).hexdigest())
    old_anomalies = json.loads((CURRENT.parent / "m68k_benchmark_anomalies.json")
                               .read_text(encoding="utf-8"))
    new_anomalies = json.loads((run_dir / "anomalies.json").read_text(encoding="utf-8"))
    spreads = {row["case_id"]: row for row in old_anomalies["series_spread"]}
    spreads.update({row["case_id"]: row for row in new_anomalies["series_spread"]})
    anomalies = dict(old_anomalies, series_spread=[spreads[row["case_id"]] for row in merged_rows],
                     load_disturbances=[row for row in old_anomalies["load_disturbances"]
                                        if row["case_id"] not in replacements],
                     failures=[row for row in old_anomalies["failures"]
                               if row["case_id"] not in replacements])
    baseline_comparison = compare_baseline(load_snapshot(BASELINE), merged)
    related = compare_related(merged_rows, CASES)
    a7 = compare_a7(merged_rows, CASES)
    merged.pop("host", None)
    merged.pop("manifest_sha256", None)
    write_snapshot(CURRENT, merged, merged_csv)
    publish_reports(CURRENT.parent, merged["source_run"], anomalies, baseline_comparison,
                    related, a7, merged["case_sources"])
    print(f"Refreshed {len(replacements)} current cases from {manifest['run_id']}")


def measure_command(arguments, archive):
    archive.phase("argument selection")
    selector = None
    if arguments[:1] and arguments[0] in ("case", "cases", "mnemonic", "opcode"):
        if len(arguments) < 2:
            raise ValueError(f"{arguments[0]} requires a selection")
        selector, arguments = tuple(arguments[:2]), arguments[2:]
    values = {}
    if len(arguments) % 2:
        raise ValueError("expected duration-ms N and series N")
    for key, value in zip(arguments[::2], arguments[1::2], strict=True):
        if key not in ("duration-ms", "series") or key in values:
            raise ValueError(f"unknown or repeated parameter: {key}")
        values[key] = int(value)
    return measure(selector, values.get("duration-ms"), values.get("series"), archive)


def main(argv):
    if argv[:1] == ["analyze"] and len(argv) == 2:
        analyze(argv[1])
    elif argv[:1] == ["refresh"] and len(argv) == 2:
        refresh_current(argv[1])
    elif argv[:1] == ["measure"]:
        return run_reported("CPU benchmark", [sys.executable, str(Path(__file__).resolve()), *argv],
                            lambda report: measure_command(argv[1:], report))
    else:
        raise ValueError("use measure [case ID|cases FILE|mnemonic NAME|opcode XXXX] "
                         "[duration-ms N] [series N], analyze RUN_DIRECTORY, "
                         "or refresh RUN_DIRECTORY")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except KeyboardInterrupt:
        print("Error: benchmark measurement interrupted", file=sys.stderr)
        sys.exit(130)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"Error: {error}", file=sys.stderr)
        sys.exit(1)

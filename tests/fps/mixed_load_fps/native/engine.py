"""Run the Mixed Load FPS benchmark and archive its original measurement."""

import json
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

from tools.artifacts.verification_case_report import run_reported
from tools.native_pgo import prepare_native_build
from tools.repository import REPO_ROOT
from performance_evidence import benchmark_cargo_environment

from ...execution import SAMPLE_TIMEOUT, build_native, command, local_build_overrides, native_artifact, native_build_command

NATIVE_MIXED_LOAD_FPS_WORKER = "--_native-mixed-load-fps"
PACKAGE, KIND, EXAMPLE = "machine_loop", "example", "mixed_load_fps"


def build_example(*, training=None):
    return build_native(PACKAGE, KIND, EXAMPLE, training=training)


def measure(executable, *, env=None):
    return json.loads(command([str(executable), "peak"], env=env,
                              timeout=SAMPLE_TIMEOUT, windows_process_tree=True))


def read_metrics(output, mode):
    # Native stdout consists of per-series console lines followed by one JSON object.
    start = output.find("\n{\n")
    if start == -1:
        return None
    value, _ = json.JSONDecoder().raw_decode(output[start + 1:])
    if value.get("mode") != mode:
        return None
    return value


def run(arguments, archive, *, report_artifact=False):
    archive.phase("build", arguments=arguments)
    settings = prepare_native_build(REPO_ROOT, package=PACKAGE, kind=KIND, name=EXAMPLE, cargo_profile="release",
                                    environment=benchmark_cargo_environment())
    build = subprocess.run([*native_build_command(PACKAGE, KIND, EXAMPLE, ()), "--target", settings.target],
                           cwd=REPO_ROOT, env=settings.environment, capture_output=True, text=True, encoding="utf-8",
                           errors="replace")
    if build.returncode and local_build_overrides():
        print(f"FPS build exited {build.returncode} with local release overrides.", file=sys.stderr)
        return build.returncode
    if build.stderr:
        print(build.stderr, end="", file=sys.stderr)
    build_log = archive.attachment("cargo-build.log")
    if build_log:
        try:
            build_log.write_text(build.stdout + build.stderr, encoding="utf-8")
            archive.event("build_log", artifact=archive.link(build_log))
        except OSError as error:
            archive.record_error(error)
    if build.returncode:
        return build.returncode
    executable, build_identity = native_artifact(build.stdout, settings)
    if report_artifact:
        print(f"[INFO] Mixed Load FPS executable SHA-256: {build_identity['sha256']}", flush=True)
    if arguments[:1] in (["audit"], ["bench"]):
        mode, *options = arguments
    else:
        mode, options = "bench", arguments
    command = [str(executable), mode, *options]
    identity = dict(suite="machine_loop", id="mixed_load_fps", attempt=1)
    archive.phase("measurement", command=command)
    with tempfile.TemporaryDirectory(prefix="mixed-load-fps-") as temporary:
        output = archive.attachment("mixed-load-fps-execution.log")
        if output:
            try:
                output.touch(exist_ok=False)
            except OSError as error:
                archive.record_error(error)
                output = None
        log = output or Path(temporary) / "execution.log"
        if output:
            archive.event("execution_log", artifact=archive.link(output))
        info_only = "--help" in arguments
        if not info_only:
            archive.event("case_selected", **identity)
            archive.event("case_started", **identity)
        with log.open("w", encoding="utf-8") as stream:
            started = time.perf_counter()
            code = subprocess.call(command, cwd=REPO_ROOT, stdout=stream, stderr=subprocess.STDOUT)
            elapsed = time.perf_counter() - started
        with log.open(encoding="utf-8", errors="replace") as stream:
            shutil.copyfileobj(stream, sys.stdout)
        if info_only:
            return code
        text = log.read_text(encoding="utf-8", errors="replace")
        try:
            metrics = read_metrics(text, mode)
        except ValueError as error:
            archive.record_error(error)
            metrics = None
        detail = next((line for line in text.splitlines() if line.startswith("Error:")), None)
        series = [
            {"series": int(number), "fields": int(fields), "seconds": float(seconds),
             "milliseconds_per_field": float(milliseconds), "fields_per_second": float(rate)}
            for number, fields, seconds, milliseconds, rate in re.findall(
                r"^series=(\d+) fields=(\d+) seconds=([^ ]+) ms_per_field=([^ ]+) fields_per_second=(\S+)$",
                text, re.MULTILINE)
        ]
        archive.event("case_finished", **identity, exit_code=code, seconds=elapsed,
                      outcome="failed" if code else "passed", detail=detail, stack=None,
                      artifact=archive.link(output), metric_units={"series_seconds": "seconds",
                      "milliseconds_per_field": "ms per field", "fields_per_second": "fields per second"},
                      native=metrics, displayed_series=series, build=build_identity)
        archive.event("counts", selected=1, started=1, completed=1)
        if metrics is None and not code:
            archive.record_error("The native run emitted no readable metrics")
    return code


def worker_command(root, *arguments):
    return [sys.executable, str(root / "tools/verify/verify.py"), NATIVE_MIXED_LOAD_FPS_WORKER, *arguments]


def run_worker(argv):
    report_artifact = argv[:1] == ["--report-artifact"]
    arguments = argv[1:] if report_artifact else argv
    try:
        return run_reported("Mixed Load FPS benchmark", worker_command(REPO_ROOT, *argv),
                            lambda report: run(arguments, report, report_artifact=report_artifact))
    except KeyboardInterrupt:
        return 130
    except (OSError, ValueError) as error:
        print(f"Error: {error}", file=sys.stderr)
        return 1

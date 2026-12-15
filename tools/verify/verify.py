#!/usr/bin/env python3
"""Run explicitly selected repository checks and report their actual outcomes."""
import json
import subprocess
import sys
import io
from contextlib import redirect_stderr
from datetime import datetime
from pathlib import Path
import tempfile
import time
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.artifacts.verification_case_report import CaseReport, run_reported
from cli import parse_args
from commands import (
    NATIVE_APPLICATIONS, NATIVE_MIXED_LOAD_FPS_WORKER, SELECTED_FPS_WORKER, select_phases,
)
from execution import COMMAND_LOG, execute_command, print_info, result_label
from tools.repository import REPO_ROOT, collect_changes
from timing_report import measurement, publish

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")


def main(argv=None):
    started = time.perf_counter()
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:1] == [NATIVE_MIXED_LOAD_FPS_WORKER]:
        from fps.mixed_load_fps.native import engine

        return engine.run_worker(argv[1:])
    if argv[:1] == [SELECTED_FPS_WORKER]:
        return run_fps_worker(argv[1:])
    separator = argv.index("--") if "--" in argv else len(argv)
    preview = not argv or any(value in argv[:separator] for value in ("--plan", "--help", "-h"))
    if preview:
        return select_and_run(argv, started)
    return run_reported("Verifier", [sys.executable, str(REPO_ROOT / "tools/verify/verify.py"), *argv],
                        lambda report: select_and_run(argv, started, report), cwd=REPO_ROOT)


def run_fps_worker(words):
    from fps import runner, selection

    try:
        action, *options = words
        if action == "compare":
            directory, = options
            return runner.compare(directory)
        suite, selector, platform, *results = options
        if len(results) > 1 or action not in ("inventory", "check", "measure"):
            raise ValueError("Invalid FPS operation or results directory")
        cases = selection.select_cases(suite, None if selector == "-" else selector, platform)
        if action == "inventory":
            return runner.inventory(cases)
        directory = Path(results[0]) if results else None
        return runner.run(cases, directory, check=action == "check")
    except (OSError, ValueError) as error:
        print(f"[ERROR] {error}")
        return 2


def component_diagnostic(action, words):
    if action == "inventory":
        from component_performance import inventory

        for case in inventory(words[1] if words else None):
            print(f"{case['case_id']} ({case['platform']}, {case['group']}) {case['description']}")
        return 0
    from component_performance_peak import compare_run

    try:
        summary = compare_run(Path(words[0]))
    except (OSError, ValueError, KeyError) as error:
        print(f"[ERROR] Cannot compare the component run. {error}")
        return 1
    print(json.dumps(summary, indent=2))
    return 0 if summary["status"] == "passed" else 1


def standalone_english(args):
    return args.command == "check" and args.name == "english"


def select_and_run(argv, started, archive=None):
    if archive:
        archive.phase("argument selection")
    if archive:
        original = sys.stderr
        with redirect_stderr(io.StringIO()) as diagnostics:
            try:
                parser, args = parse_args(argv)
            except SystemExit:
                archive.event("selection_error", detail=diagnostics.getvalue(), started=0)
                raise
            finally:
                original.write(diagnostics.getvalue())
    else:
        parser, args = parse_args(argv)
    if args is None:
        return 0
    try:
        return run_verification(parser, args, started, archive)
    except OSError as error:
        if archive:
            archive.event("invocation_error", detail=str(error))
        print(f"{result_label(False)} Verification I/O error: {error}")
        return 2 if standalone_english(args) else 1
    except KeyboardInterrupt:
        if archive:
            archive.event("interrupted")
        print(f"{result_label(False)} Verification interrupted.")
        return 130


def run_verification(parser, args, started, archive=None):
    """Execute diagnostics or the selected completion phases."""
    if archive:
        archive.phase("work selection")
    automatic_python = args.command == "test" and args.kind == "python" and args.words == ["changed"]
    commit = args.command == "commit"
    batch = args.command == "bench" and args.family in ("all", "components")
    operation = args.words[0] if batch and args.words else ""
    calibration = batch and operation == "measure"
    cases = ()
    try:
        if args.results_dir is not None and not args.results_dir.strip():
            raise ValueError("--results-dir requires a nonempty path")
        results_dir = (REPO_ROOT / args.results_dir).resolve() if args.results_dir else None
        changes = collect_changes(REPO_ROOT) if automatic_python else ()
        phases = select_phases(args, changes, results_dir=results_dir)
        if commit or batch and operation in ("measure", "check"):
            from performance_batch import select_batch

            backend = "component" if batch and args.family == "components" else None
            cases = select_batch(args.words[1:] if batch else (), backend=backend)
    except (RuntimeError, OSError, ValueError) as error:
        if archive:
            archive.event("selection_error", detail=str(error), started=0)
        parser.error(str(error))
    if results_dir is not None:
        phases = [(phase, [(name, command,
                            {**overrides, "SINGLESTEP_RESULTS_DIR": str(results_dir / "singlestep")}
                            if "tools/verify/run_singlestep.py" in command else overrides)
                           for name, command, overrides in commands])
                  for phase, commands in phases]
    native_skip = "The three native floppy cases run only on Windows."
    if args.command == "test" and args.kind == "e2e":
        native_skip = "Native end-to-end cases run only on Windows with the MSVC Rust target."
    if args.plan:
        print("[PLAN] Preview only; no checks or tests will run.")
        if results_dir is not None:
            print(f"[PLAN] Verifier logs: {results_dir / 'verify'}")
        for phase, commands in [] if commit and args.performance_only else phases:
            if phase == "Coverage":
                print("[PLAN] Coverage artifacts: a fresh run directory under .agent/tmp/coverage/")
            if phase == NATIVE_APPLICATIONS and not commands:
                print(f"  [SKIP] {native_skip}")
            for name, command, overrides in commands:
                if phase == "Coverage":
                    command = [*command, "--run-dir", "<coverage-run-dir>"]
                print(f"  {phase}: {name}\n    {subprocess.list2cmdline(command)}")
                if overrides:
                    print(f"    Environment: {overrides}")
        if batch and operation in ("inventory", "compare"):
            print(f"  Performance: Component {operation}")
        if cases:
            from performance_batch import preview

            if commit and args.performance_only:
                print("[PLAN] Require matching ordinary commit results before benchmark preparation.")
                if args.reuse_performance:
                    print(f"[PLAN] Revalidate retained performance report: {args.reuse_performance}")
                if args.recheck_pgo:
                    print(f"[PLAN] Train or reuse a provisional native PGO profile and measure only the valid native "
                          f"slowdowns in {args.recheck_pgo}.")
                    return 0
                if args.verify_pgo:
                    print(f"[PLAN] Verify the full selection and native release builds with the provisional profile "
                          f"retained for {args.verify_pgo}.")
            preview(cases, calibration=calibration, pending=commit and args.ordinary_only)
        return 0
    if any(phase == NATIVE_APPLICATIONS and not commands for phase, commands in phases):
        print(f"[SKIP] {native_skip}")
    if args.command == "test" and args.kind == "e2e" and args.action == "inventory":
        return 0
    if not batch and not cases and not any(commands for _, commands in phases):
        if archive:
            archive.event("empty_selection", started=0)
            archive.event("counts", started=0, completed=0)
        print("[INFO] No Python tool contracts selected: their inputs are unchanged."
              if automatic_python else "[INFO] No checks or tests selected.")
        return 0
    if archive:
        archive.phase("execution")
        for phase, commands in [] if commit and args.performance_only else phases:
            for name, command, overrides in commands:
                archive.event("command_selected", phase=phase, name=name, command=command, overrides=overrides)
    try:
        if batch and cases:
            return run_performance(results_dir, cases, archive, calibration=calibration)
        if batch and operation in ("inventory", "compare"):
            return component_diagnostic(operation, args.words[1:])
        if commit:
            return execute_commit(args, phases, results_dir, cases, started, archive)
        return execute_diagnostic(args, phases, results_dir, started, archive)
    finally:
        if archive:
            archive.merge_children()


def run_performance(directory, cases, archive, **options):
    from performance_batch import run

    if archive:
        archive.phase("performance batch")
    code, path, report = run(REPO_ROOT, directory, cases, **options)
    if archive:
        archive.event("performance_batch", artifact=archive.link(path), outcome=report["status"],
                      pending=report["pending"])
    return code


def execute_commit(args, phases, results_dir, cases, started, archive):
    import commit_handoff as handoff
    from performance_batch import RESULTS_FOLDER

    directory = results_dir or REPO_ROOT / ".agent/tmp/verification/commit-runs" / uuid4().hex
    outputs = (*handoff.ordinary_outputs(directory), directory / RESULTS_FOLDER)
    selection = handoff.schedule(phases)
    if args.performance_only:
        reports = {option: (REPO_ROOT / path).resolve() for option, path in (
            ("reuse", args.reuse_performance), ("recheck_pgo", args.recheck_pgo), ("verify_pgo", args.verify_pgo),
        ) if path is not None}
        try:
            ordinary, evidence = handoff.read_success(REPO_ROOT, directory, selection, args.no_coverage)
            source = ordinary["source"]
        except (OSError, ValueError, KeyError, TypeError) as error:
            code = run_performance(directory, cases, archive, **reports,
                                   blocked=f"Cannot use ordinary commit results: {error}")
        else:
            code = run_performance(directory, cases, archive, ordinary=evidence, candidate=source, **reports)
        operation = "native PGO targeted recheck (diagnostic)" if args.recheck_pgo else "commit verification"
        print(f"{result_label(code == 0)} {operation}")
        return code

    source = handoff.snapshot(REPO_ROOT, outputs)
    earlier = {}
    if args.ordinary_only:
        try:
            prior, prior_result = handoff.read_success(REPO_ROOT, directory, selection, args.no_coverage)
            changes = handoff.differences(prior["source"], source)
            if changes and all(handoff.formatting_only(path, difference) for path, difference in changes.items()):
                earlier = {"result": prior_result, "changes": changes}
        except (OSError, ValueError, KeyError, TypeError):
            pass
    handoff.start(directory)
    commands = phases if not earlier else [
        (phase, [item for item in groups if item[0] in handoff.REFRESH_CHECKS])
        for phase, groups in phases
    ]
    rows = []
    code = execute_diagnostic(args, commands, results_dir, started, archive, observed=rows)
    if earlier:
        refreshed = {(row["phase"], row["group"]): row for row in rows}
        rows = [refreshed.get((row["phase"], row["group"]), row) for row in prior["checks"]]
    record = {"schema": 1, "no_coverage": args.no_coverage, "source": source, "selection": selection,
              "checks": rows, "status": "interrupted" if code == 130 else "failed"}
    if earlier:
        record["retained_ordinary"] = earlier
    try:
        if code == 0 and not handoff.successful_rows(selection, rows):
            raise ValueError("An ordinary commit check has no valid passing outcome")
        if code == 0 and handoff.snapshot(REPO_ROOT, outputs) != source:
            raise ValueError("The source checkout changed during ordinary verification")
        if code == 0:
            record.update(coverage=handoff.capture_coverage(REPO_ROOT, rows), status="passed")
    except (OSError, ValueError) as error:
        record["reason"] = str(error)
        print(f"{result_label(False)} {error}", flush=True)
        code = 1
    evidence = handoff.finish(REPO_ROOT, directory, record)
    print(f"[INFO] Ordinary commit results: {evidence['path']}", flush=True)
    if archive:
        archive.event("ordinary_commit", outcome=record["status"], artifact=evidence["path"])
    if args.ordinary_only:
        print(f"[PENDING] Performance batch ({len(cases)} cases)")
        return code
    pending = "Required ordinary commit checks did not pass" if code else None
    final_code = run_performance(directory, cases, archive, ordinary=evidence, candidate=source, blocked=pending)
    code = code or final_code
    print(f"{result_label(code == 0)} commit verification")
    return code


def retain_timing(archive, root, timing):
    if "path" in timing:
        artifact = archive.copy(root / timing["path"], "test-runtime-report.md")
        archive.event("command_timing", artifact=archive.link(artifact), sha256=timing["sha256"])



def reserve_group(archive, phase, name, commands):
    if not archive or not archive.reference():
        return None
    argv = commands[0][1] if len(commands) == 1 else [name]
    group = CaseReport.reserve("Verification command group", argv, REPO_ROOT, archive.child_environment())
    if group.reference():
        archive.event("group_started", phase=phase, group=name, invocation_id=group.id,
                      artifact=archive.link(group.path))
    group.phase(phase, group=name)
    return group



def group_command(report, command, overrides, index, log_level, log_dir, check_unused=None):
    context = overrides
    if report:
        context = report.child_environment(overrides)
        log = report.attachment(f"command-{index + 1}.log")
        if log:
            context[COMMAND_LOG] = str(log)
        report.event("command_started", command=command, artifact=report.link(log))
    options = {"check_unused": check_unused} if check_unused is not None else {}
    code, detail, seconds = execute_command(command, context, log_level=log_level, log_dir=log_dir, **options)
    if report:
        report.event("command_finished", command=command, outcome="passed" if code == 0 else "failed",
                     detail=detail, seconds=seconds, exit_code=code)
        if log and not log.is_file():
            # Tests may replace the executor. A real launch error is already returned by it.
            if detail.startswith("Cannot launch command"):
                report.record_error("Command log is unavailable")
    return code, detail, seconds



def finish_group(report, code):
    if report:
        report.merge_children()
        report.finish(code)



def allocate_coverage_run(root):
    coverage_root = root / ".agent/tmp/coverage"
    coverage_root.mkdir(parents=True, exist_ok=True)
    return Path(tempfile.mkdtemp(dir=coverage_root, prefix=f"run-{datetime.now():%Y-%m-%d_%H-%M-%S}-"))


def report_incomplete_coverage(name, status, directory, log_dir):
    print(f"{result_label(False)} Coverage {status} at {name}. "
          f"Artifacts retained in {directory}. Verifier logs: {log_dir}", flush=True)


def execute_diagnostic(args, phases, results_dir, started, archive=None, *, observed=None):
    own_report = args.command == "runner" and args.action in ("bench", "analyze", "refresh")
    native_english_status = standalone_english(args)
    workspace_test = args.command == "test" and args.kind == "rust" and args.words == ["workspace"]
    check_unused = None
    if workspace_test:
        # Stock Cargo treats warnings as advisory on the workspace diagnostic route.
        check_unused = False
    elif args.command == "check" and args.name == "unused" and args.words[0] == "dependencies":
        check_unused = True
    error_code = 2 if native_english_status else 1
    directory = None if own_report else REPO_ROOT / ".agent/tmp/verification/diagnostics" / uuid4().hex
    phase_timings = [
        [measurement(phase, name, name, "missing", commands=[command])
         for name, command, _ in commands]
        for phase, commands in phases
    ]
    timings = [row for rows in phase_timings for row in rows]
    active = None
    exit_code = 0
    blocked = False
    try:
        for (phase, commands), rows in zip(phases, phase_timings):
            if not commands:
                continue
            if phase != "Preflight" and blocked:
                print("[MISSING] Expensive checks deferred until preliminary blockers pass.")
                continue
            coverage_run = None
            log_dir = results_dir / "verify" if results_dir else None
            if phase == "Coverage":
                print_info("Building/reusing Cargo tests WITH coverage instrumentation.")
                try:
                    coverage_run = allocate_coverage_run(REPO_ROOT)
                except OSError as error:
                    print(f"{result_label(False)} Cannot allocate coverage run directory: {error}", flush=True)
                    timings.append(measurement(phase, "Run directory allocation", "Run directory allocation", "failed"))
                    exit_code = error_code
                    continue
                except KeyboardInterrupt:
                    print(f"{result_label(False)} Coverage interrupted during run directory allocation.", flush=True)
                    raise
                print_info(f"Coverage run: {coverage_run}")
                log_dir = coverage_run if log_dir is None else log_dir
                if archive:
                    archive.event("coverage_run", directory=str(coverage_run), log_directory=str(log_dir))
                commands = [(name, [*command, "--run-dir", str(coverage_run)], overrides)
                            for name, command, overrides in commands]
                for (_, command, _), row in zip(commands, rows):
                    row["commands"] = [command]
            elif any(command[0] == "cargo" for _, command, _ in commands):
                print_info("Building/reusing Cargo artifacts WITHOUT coverage instrumentation.")
            for (name, command, overrides), row in zip(commands, rows):
                active = row
                print(f"[RUN] {name}", flush=True)
                group = None
                code = None
                command_started = time.perf_counter()
                try:
                    group = reserve_group(archive, phase, name, [(name, command, overrides)])
                    native_code, detail, elapsed = group_command(
                        group, command, overrides, 0, args.log_level, log_dir, check_unused)
                    if native_code == 130:
                        raise KeyboardInterrupt
                    ok = type(native_code) is int and native_code == 0
                    native_status = native_english_status or workspace_test
                    code = native_code if native_status and type(native_code) is int else int(not ok)
                    if workspace_test and command[:3] == ["cargo", "nextest", "run"] and code:
                        # The workspace diagnostic exposes Cargo's failure status. The command log
                        # and case report still contain the original Nextest status.
                        code = 101 if code > 0 else code
                except KeyboardInterrupt:
                    code = 130
                    if coverage_run is not None:
                        report_incomplete_coverage(name, "interrupted", coverage_run, log_dir)
                    raise
                except (OSError, RuntimeError) as error:
                    if coverage_run is None:
                        raise
                    code, ok, detail = error_code, False, str(error)
                    elapsed = time.perf_counter() - command_started
                finally:
                    finish_group(group, code)
                row.update(status="executed" if ok else "failed", seconds=elapsed)
                active = None
                if not ok:
                    exit_code = code
                blocked = blocked or phase in ("Preflight", "Build checks") and not ok
                print(f"{result_label(ok)} {name} ({elapsed:.2f}s): {detail}", flush=True)
                if not ok and coverage_run is not None:
                    report_incomplete_coverage(name, "failed", coverage_run, log_dir)
                if not ok and (workspace_test or phase == "Coverage"
                               or args.command == "runner" and args.action in ("bench", "profile")):
                    break
    except (KeyboardInterrupt, OSError, RuntimeError) as error:
        if own_report:
            raise
        if isinstance(error, KeyboardInterrupt):
            exit_code = 130
            status = "interrupted"
            print(f"{result_label(False)} Verification interrupted. Repeat the command after its processes stop.")
        else:
            exit_code = error_code
            status = "failed"
            print(f"{result_label(False)} Diagnostic execution failed: {error}")
        if active is None:
            timings.append(measurement("Verification", "Diagnostic", "Diagnostic", status))
        else:
            active["status"] = status
    if directory is not None:
        try:
            published = publish(REPO_ROOT, REPO_ROOT, directory, args.command, timings, time.perf_counter() - started)
            if archive:
                retain_timing(archive, REPO_ROOT, published)
        except (OSError, RuntimeError) as error:
            print(f"{result_label(False)} Cannot write timing report: {error}")
            if exit_code != 130:
                exit_code = error_code
    if observed is not None:
        observed.extend(timings)
    else:
        print(f"{result_label(exit_code == 0)} {args.command} verification")
    return exit_code



if __name__ == "__main__":
    sys.exit(main())

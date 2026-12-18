"""Authoritative completion profiles and diagnostic command selection."""
import sys
from pathlib import Path
from coverage_run import NEXTEST_RUN, SCRIPT as COVERAGE_LAUNCHER
from rust_test_commands import BUILD_INVENTORY, doctest_command, libtest_flags, nextest_build_args, nextest_run, nextest_test_args
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.repository import REPO_ROOT, workspace_packages


CAPTURE_CONTRACTS = "Workflow capture contracts"
PUBLIC_PROBE = "tools/verify/unused_public.py"
NATIVE_MIXED_LOAD_FPS_WORKER = "--_native-mixed-load-fps"
SELECTED_FPS_WORKER = "--_fps"
NATIVE_APPLICATIONS = "Windows native applications"
ORDINARY_WORKSPACE_ARGS = ("--workspace", "--exclude", "cpu_tests")


def singlestep_command(profile="verification", case=None, exact=False, tool_args=()):
    command = [sys.executable, "tools/verify/run_singlestep.py", "--profile", profile]
    if case:
        command += ["--case", case]
    if exact:
        command.append("--exact")
    if tool_args:
        command.extend(("--", *tool_args))
    return command


def full_singlestep():
    return ("Full SingleStepTests", singlestep_command(), {})


NATIVE_E2E = {
    "APP-01": ("Workbench", "workbench/test_workbench_file_copy.py", (),
               "Copy a Workbench disk and read it back after relaunch"),
    "APP-02": ("X-Copy", "xcopy/test_xcopy_doscopy.py", (),
               "Run DOSCOPY with Verify and compare both mounted ADF files"),
    "EXT-06": ("Vigilante", "vigilante/test_vigilante_title_and_ram.py", (),
               "Compare the final title frame and both complete RAM banks"),
    "NATIVE-INPUT-01": ("Player Right Arrow", "native_player_input/test_right_arrow.py", (),
                        "Hold Right Arrow on the Windows desktop and observe Disk Patrol move right"),
    "native-library-quicksave": ("Library quicksave", "native_quicksave/test_native_quicksave.py",
                                 ("--launch", "library"), "Restore Studio edits in a Library game"),
    "native-diagnostic-quicksave": ("Diagnostic quicksave", "native_quicksave/test_native_quicksave.py",
                                    ("--launch", "diagnostic"), "Restore Studio edits after a diagnostic launch"),
    "native-game-floppy-01": ("Native Game floppy writes", "game_floppy/test_native_game_floppy.py",
                              (), "Persist both floppy writes from one Game frame"),
}
BROWSER_E2E = {
    "disk-write-back": ("Browser disk write-back", "browser_disk_write_back/test_disk_write_back.py",
                        ("--visible",), "Write and reopen guest disks and restore saved progress"),
    "worker-runtime": ("Browser worker runtime", "browser_worker_runtime/test_worker_runtime.py",
                       ("--visible",), "Check machine-worker startup and scheduling"),
    "browser-game-floppy-01": ("Browser Game floppy writes", "game_floppy/test_browser_game_floppy.py",
                               (), "Commit both floppy writes from one Game frame in IndexedDB"),
}
MILESTONE_NATIVE_IDS = ("APP-01", "APP-02", "EXT-06")


def e2e_commands(cases, case_ids):
    commands = []
    for case_id in case_ids:
        label, script, options, _ = cases[case_id]
        commands.append((f"{case_id} {label}", [sys.executable, f"tests/e2e/{script}", *options], {}))
    return commands


def milestone_native_commands():
    return e2e_commands(NATIVE_E2E, MILESTONE_NATIVE_IDS) if sys.platform == "win32" else []


def e2e_phases(args):
    from cli import keyword_values

    case_id = keyword_values(args.words, ("case",)).get("case")
    if args.action == "inventory" and case_id is not None:
        raise ValueError("Inventory accepts a group. Use run case ID for exact selection.")
    native = tuple(case for case in NATIVE_E2E if args.group != "browser" and case_id in (None, case))
    browser = tuple(case for case in BROWSER_E2E if args.group != "native" and case_id in (None, case))
    if not native and not browser:
        raise ValueError(f"No end-to-end case {case_id!r} in the selected group")
    if args.action == "inventory":
        for cases, ids, group, platform in (
            (NATIVE_E2E, native, "native", "Windows MSVC"),
            (BROWSER_E2E, browser, "browser", "Chromium"),
        ):
            for identifier in ids:
                print(f"{identifier} ({group}, {platform}) - {cases[identifier][3]}")
        return []
    if case_id in native and sys.platform != "win32":
        raise ValueError("The selected native case runs only on Windows with the MSVC Rust target")
    phases = []
    if native:
        runnable = e2e_commands(NATIVE_E2E, native) if sys.platform == "win32" else []
        phases.append((NATIVE_APPLICATIONS, runnable))
    if browser:
        phases.extend([*browser_build_phases(), ("Browser integration", e2e_commands(BROWSER_E2E, browser))])
    return phases


def browser_build_phases():
    return [
        ("Build checks", [item for item in select_quality_commands() if item[0] == WEB_BUILD]),
        ("Build checks", [("Browser observation build",
                           [sys.executable, "tests/e2e/browser_support.py", "build"], {})]),
    ]


def coverage_export_command(*args):
    return ("Export ordinary crate coverage", [sys.executable, COVERAGE_LAUNCHER, "export", *args], {})


def coverage_report_command(*args):
    return ("Ordinary crate coverage summary", [sys.executable, "tools/verify/coverage_report.py", *args], {})


def select_coverage_commands(package=None):
    """Measure ordinary workspace tests or all ordinary tests of one package."""
    test_args = ["-p", package] if package is not None else ORDINARY_WORKSPACE_ARGS
    report_scope = ["--package", package] if package is not None else []
    return [
        ("Ordinary crate tests" if package is not None else "All ordinary crate tests",
         [sys.executable, COVERAGE_LAUNCHER, "test", *test_args], {}),
        coverage_export_command(),
        coverage_report_command(*report_scope),
    ]


def coverage_package(package):
    _, roots = workspace_packages(REPO_ROOT)
    if package not in set(roots.values()) - {"cpu_tests"}:
        raise ValueError("Coverage requires an ordinary workspace package, excluding cpu_tests")
    return package


def coverage_selection(words):
    forms = ("Use test coverage crate NAME, test coverage workspace, test coverage export RUN_DIR, "
             "or test coverage report RUN_DIR [crate NAME]")
    if words == ["workspace"]:
        return ("Coverage", select_coverage_commands())
    if len(words) == 2 and words[0] == "crate" and words[1].strip():
        return ("Coverage", select_coverage_commands(coverage_package(words[1])))
    if len(words) < 2 or not words[1].strip():
        raise ValueError(forms)
    action, directory, *scope = words
    run_args = ["--run-dir", str((REPO_ROOT / directory).resolve())]
    if action == "export" and not scope:
        return ("Diagnostics", [coverage_export_command(*run_args)])
    if action == "report":
        if not scope:
            return ("Diagnostics", [coverage_report_command(*run_args, "--saved-scope")])
        if len(scope) == 2 and scope[0] == "crate" and scope[1].strip():
            return ("Diagnostics", [coverage_report_command(*run_args, "--package", coverage_package(scope[1]))])
    raise ValueError(forms)


WEB_BUILD = "WebAssembly build"
WEB_QUALITY_CHECKS = {WEB_BUILD, "Floppy media public API"}


def select_quality_commands():
    """Declare external quality commands; the verifier only runs them."""

    def script(name, *args):
        return [sys.executable, f"tools/verify/check/{name}.py", *args]

    return [
        ("Obsidian Frontmatter", script("check_obsidian_frontmatter"), {}),
        ("Formatting", ["cargo", "fmt", "--all", "--", "--check"], {}),
        ("Clippy Invariants", script("check_clippy_policy"), {}),
        (WEB_BUILD, [sys.executable, "tools/app.py", "browser", "build"], {}),
        ("Floppy media public API", script("check_floppy_image_api"), {}),
        ("Architecture Rules", script("check_architecture"), {}),
        ("Hardware Quality", script("audit_hardware_quality"), {}),
        ("Code Quality", script("audit_code_quality"), {}),
    ]


TIER1_UNIT_CRATES = [
    "agnus", "cia", "config", "denise", "disassembler", "floppy", "frame_builder",
    "game_ports", "keyboard", "cpu", "paula", "memory_bus", "rtc",
]

TIER2_INTEGRATION_CRATES = ['memory_bus', 'machine_loop', 'debugger', 'gui']


def select_diagnostic_commands(unit=False, integration=False):
    """Run each requested tier with Cargo's default target selection."""
    commands = []
    for enabled, label, packages in (
        (unit, "Tier 1 ordinary crate tests", TIER1_UNIT_CRATES),
        (integration, "Tier 2 integration tests", TIER2_INTEGRATION_CRATES),
    ):
        if enabled:
            selectors = [arg for package in packages for arg in ("-p", package)]
            commands.extend(((label, nextest_run(selectors), {}),
                             (f"{label} doctests", doctest_command(selectors), {})))
    return commands



PYTHON_SUITES = (
    ("Bootstrap contracts", "tools/bootstrap/tests", "milestone"),
    ("Graphify contracts", "tools/graphify/tests", "milestone"),
    ("Conversion contracts", "tools/bootstrap/conversion/tests", "milestone"),
    ("HTML conversion contracts", "tools/bootstrap/html-to-markdown/tests", "milestone"),
    ("PDF conversion contracts", "tools/bootstrap/pdf-to-markdown/tests", "milestone"),
    ("Book review contracts", "tools/bootstrap/book-to-markdown/tests", "milestone"),
    ("RAG MCP contracts", "tools/amiga-rag-mcp-server/tests", "milestone"),
    ("Artifact report contracts", "tools/artifacts/tests", "commit"),
    ("Verification CLI contracts", "tools/verify/tests", "commit"),
    (CAPTURE_CONTRACTS, "tools/telemetry/tests", "commit"),
    ("Application and repository contracts", "tools/tests", "commit"),
    ("Worktree contracts", "tools/worktree/test", "commit"),
    ("Test launcher contracts", "tools/test_launchers/tests", "commit"),
    ("Kickstart copy contracts", "tests/kickstarts/tests", "commit"),
    ("Vigilante checkpoint contracts", "tests/e2e/vigilante", "commit"),
    ("Floppy media contracts", "tests/media", "commit"),
    ("FPS contracts", "tests/fps", "commit"),
    ("Design vault contracts", "tools/scripts/tests", "commit"),
    ("Roadmap checker contracts", "tools/skills/tests", "commit"),
)

CAPTURE_TEST_INPUTS = (
    "tools/verify/run_tests.py", "tools/verify/worker_processes.py",
    "tools/artifacts/verification_case_report.py", "tools/repository.py",
    "tools/verify/tests/git_fixtures.py", "tools/verify/tests/fixtures/build_repositories.py",
)

PYTHON_INPUTS = {
    "Bootstrap contracts": (
        "tools/bootstrap/tests/", "tools/bootstrap/bootstrap.ps1",
        "tools/bootstrap/bootstrap_rag.ps1", "tools/bootstrap/ensure_qdrant.ps1",
        "tools/bootstrap/bootstrap_graphify.ps1",
    ),
    "Graphify contracts": ("tools/graphify/",),
    "Conversion contracts": (
        "tools/bootstrap/conversion/", "tools/bootstrap/html-to-markdown/",
        "tools/bootstrap/pdf-to-markdown/",
        "tools/bootstrap/bootstrap_documentation.ps1", "tools/bootstrap/bootstrap.ps1",
    ),
    "HTML conversion contracts": (
        "tools/bootstrap/html-to-markdown/", "tools/bootstrap/conversion/",
    ),
    "PDF conversion contracts": (
        "tools/bootstrap/pdf-to-markdown/", "tools/bootstrap/conversion/",
    ),
    "Book review contracts": (
        "tools/bootstrap/book-to-markdown/", "tools/bootstrap/pdf-to-markdown/",
        "tools/bootstrap/conversion/",
    ),
    "RAG MCP contracts": ("tools/amiga-rag-mcp-server/", ".codex/config.toml"),
    "Artifact report contracts": (
        "tools/artifacts/", "tools/verify/tests/coverage_fixtures.py",
        "tools/verify/tests/test_coverage_report.py",
    ),
    "Verification CLI contracts": (
        "tools/verify/", "tools/repository.py", "tools/artifacts/verification_case_report.py",
        "tools/test_launchers/", "tools/app.py", "tools/web.py", "tools/worktree/worktree.ps1",
        "tools/graphify_query.py", "tools/skills/check_roadmap.py", "tools/verify/audit_semantic_sync.py",
        "tools/scripts/audit_vault.py",
        "tests/apps/", "tests/kickstarts/manifest.json", ".gitignore",
    ),
    "Application and repository contracts": (
        "tools/tests/", "tools/repository.py", "tools/app.py", "tools/web.py", "Trunk.toml", ".gitignore",
        "tests/browser_demo/library/", "tools/verify/tests/git_fixtures.py",
        "tools/verify/tests/fixtures/repositories.zip",
    ),
    "Worktree contracts": ("tools/worktree/", "tests/kickstarts/rom_checksum_fixture.py"),
    "Test launcher contracts": ("tools/test_launchers/", "tools/artifacts/verification_case_report.py"),
    "Kickstart copy contracts": ("tests/kickstarts/",),
    "Vigilante checkpoint contracts": ("tests/e2e/", "tests/apps/", "tests/kickstarts/"),
    "Floppy media contracts": ("tests/media/", "tests/e2e/", "tests/apps/", "tests/kickstarts/"),
    "FPS contracts": ("tests/fps/", "tools/verify/performance_evidence.py", "tools/web.py",
                      "benchmarks/floppy_fps_reference.json", "benchmarks/mixed_load_fps_reference.json"),
    "Roadmap checker contracts": ("tools/skills/check_roadmap.py", "tools/skills/tests/"),
    "Design vault contracts": ("tools/scripts/audit_vault.py", "tools/scripts/tests/"),
    CAPTURE_CONTRACTS: ("tools/telemetry/", ".gitignore", *CAPTURE_TEST_INPUTS),

}


def python_contract_input(name, path):
    return any(path.startswith(owned) if owned.endswith("/") else path == owned
               for owned in PYTHON_INPUTS[name])


def verification_contract_input(path):
    """Inputs consumed by contracts of verification and its shared launchers."""
    target = Path(path)
    vocabulary = (target.parent.as_posix() == "tools/verify/check/english_words"
                  and target.suffix == ".txt")
    return (not path.endswith(".md")
            and not vocabulary
            and python_contract_input("Verification CLI contracts", path))


def python_commands(directory=None, pattern=None, case=None, changes=None, *, profile=None, tool_args=()):
    registered_directories = {REPO_ROOT / target for _, target, _ in PYTHON_SUITES}
    if directory is None:
        selections = [(name, target) for name, target, owner in PYTHON_SUITES
                      if profile is None or owner == profile]
    else:
        selections = [("Python contracts", directory)]
    if directory is None and changes is not None:
        selections = [(name, target) for name, target in selections
                      if any(python_contract_input(name, path) for path in changes)]
        if not any(verification_contract_input(path) for path in changes):
            selections = [(name, target) for name, target in selections if name != "Verification CLI contracts"]
    result = []
    for name, target in selections:
        path = Path(target)
        if not path.is_absolute():
            path = REPO_ROOT / path
        if not path.is_dir():
            if directory is not None:
                raise ValueError(f"Python test directory does not exist: {target}")
            raise ValueError(f"{name}: Python test directory does not exist: {target}")
        resolved = path.resolve()
        if resolved == REPO_ROOT / "tools/bootstrap/book-to-markdown/tests":
            command = [sys.executable, "tools/bootstrap/book-to-markdown/run_tests.py"]
        elif resolved in registered_directories and not tool_args:
            command = [sys.executable, "tools/verify/run_tests.py", "-s", str(target), "-q"]
        else:
            command = [sys.executable, "tools/test_launchers/run_python_unit_tests.py", "discover", "-s", str(target), "-q"]
        if pattern:
            command += ["-p", pattern]
        if case:
            command += ["-k", case]
        if tool_args and resolved == REPO_ROOT / "tools/bootstrap/book-to-markdown/tests":
            command.append("--")
        command.extend(tool_args)
        result.append((name, command, {}))
    return result


def standard_harness(root):
    suites = {p.stem for p in (root / "crates/cpu_tests/tests").glob("test_*.rs") if p.is_file()}
    standard = suites - {"test_singlestep"}
    if not standard:
        raise ValueError("No standard harness test targets in crates/cpu_tests/tests")
    targets = [arg for suite in sorted(standard) for arg in ("--test", suite)]
    command = nextest_run(["--no-fail-fast", "-p", "cpu_tests", *targets], require_tests=True)
    return [("All standard harness tests", command, {})]


def rust_commands(words, exact=False, tool_args=(), *, results_dir=None):
    from cli import keyword_values
    if not words or words in (["unit"], ["integration"], ["all"]):
        tier = words[0] if words else "all"
        return select_diagnostic_commands(unit=tier in ("unit", "all"),
                                          integration=tier in ("integration", "all"))
    if words == ["workspace"]:
        results = {"SINGLESTEP_RESULTS_DIR": str(results_dir / "singlestep")} if results_dir else {}
        return [("Workspace Rust tests", nextest_run(["--workspace"]), results),
                ("Workspace doctests", doctest_command(["--workspace"]), {})]
    values = keyword_values(words, ("crate", "suite", "case"))
    if "crate" not in values:
        raise ValueError("Rust tests require crate NAME")
    if values["crate"] == "cpu_tests" and values.get("suite") == "test_singlestep":
        command = singlestep_command("test", values.get("case"), exact, tool_args)
        return [("Focused SingleStepTests", command, {})]
    build_args = ["-p", values["crate"]]
    if "suite" in values:
        build_args += ["--test", values["suite"]]
    arguments = list(tool_args)
    index = arguments.index("--") if "--" in arguments else len(arguments)
    build_args.extend(arguments[:index])
    test_args = arguments[index + 1:]
    if "case" in values:
        test_args.insert(0, values["case"])
    passthrough_exact = "--exact" in libtest_flags(test_args)
    if exact and not passthrough_exact:
        test_args.append("--exact")
    translated, doctests = nextest_build_args(build_args)
    test_options = nextest_test_args(test_args)
    require_exact = exact or passthrough_exact
    custom_benchmarks = {"--bench", "--benches", "--all-targets"}
    if (translated is None or custom_benchmarks.intersection(translated) or test_options is None
            or doctests and require_exact):
        # Nextest can run custom benchmark executables while discovering their tests.
        # Cargo also owns build and libtest options without a Nextest equivalent.
        # A combined exact selection counts ordinary cases and doctests in one Cargo run.
        command = ["cargo", "test", *build_args]
        if test_args:
            command.extend(("--", *test_args))
        return [("Focused Rust tests", command, {})]
    command = nextest_run(translated, test_options, require_tests=require_exact)
    commands = [("Focused Rust tests", command, {})]
    if doctests:
        commands.append(("Focused Rust doctests", doctest_command(build_args, test_args), {}))
    return commands


def harness_commands(words, exact=False):
    from cli import keyword_values
    scope = words[0] if words else "standard"
    if scope == "standard" and len(words) <= 1:
        return standard_harness(REPO_ROOT)
    if scope == "silicon" and len(words) == 1:
        return [full_singlestep()]
    if scope != "singlestep":
        raise ValueError("Runner tests select standard, silicon or singlestep")
    selectors = list(words[1:])
    if selectors[-1:] == ["full"]:
        selectors.pop()
    values = keyword_values(selectors, ("case", "profile"))
    profile = values.get("profile", "verification")
    if profile not in ("test", "verification", "release"):
        raise ValueError("SingleStep profile must be test, verification or release")
    return [("SingleStepTests", singlestep_command(profile, values.get("case"), exact), {})]


def unused_commands(words, results_dir):
    forms = "Use check unused dependencies [crate NAME] or check unused public {crate NAME|workspace}"
    if not words or words[0] not in ("dependencies", "public"):
        raise ValueError(forms)
    action = words[0]
    if action == "dependencies" and len(words) == 1:
        return [("Unused Rust dependencies", ["cargo", "check", "--workspace"], {})]
    if words == ["public", "workspace"]:
        label = "Workspace unused public Rust functions"
        command = [sys.executable, "tools/verify/unused_public_workspace.py"]
    else:
        if len(words) != 3 or words[1] != "crate" or not words[2].strip():
            raise ValueError(forms)
        package = words[2]
        _, roots = workspace_packages(REPO_ROOT)
        if package not in roots.values():
            raise ValueError(f"Unknown workspace package: {package}")
        if action == "dependencies":
            return [("Unused Rust dependencies", ["cargo", "check", "-p", package], {})]
        label = "Candidate unused public Rust functions"
        command = [sys.executable, PUBLIC_PROBE, package]
    if results_dir is not None:
        command += ["--results-dir", str(results_dir)]
    return [(label, command, {})]


def check_commands(name, words, results_dir=None):
    from cli import keyword_values
    labels = {"frontmatter": "Obsidian Frontmatter", "formatting": "Formatting", "clippy": "Clippy Invariants",
              "architecture": "Architecture Rules", "hardware": "Hardware Quality", "code": "Code Quality"}
    if name == "all" and not words:
        return [*check_commands("english", []), *select_quality_commands()]
    if name == "unused":
        return unused_commands(words, results_dir)
    if name == "english":
        if not words:
            scanner_args = []
        elif words[0] == "files" and len(words) > 1:
            scanner_args = ["--", *words[1:]]
        elif len(words) == 2 and words[0] == "removals" and words[1].strip():
            scanner_args = ["--removals", words[1]]
        else:
            raise ValueError("Use check english [files PATH ... | removals PATH]")
        return [("Strict English Policy",
                 [sys.executable, "tools/verify/check/check_english.py", *scanner_args], {})]
    if name == "build":
        values = keyword_values(words, ("crate",))
        target = ["-p", values["crate"]] if values else ["--workspace"]
        return [("Rust compilation", ["cargo", "check", *target], {})]
    selected_labels = WEB_QUALITY_CHECKS if name == "web" else {labels.get(name)}
    selected = [item for item in select_quality_commands() if item[0] in selected_labels]
    if words:
        if name == "architecture":
            values = keyword_values(words, ("case",))
            selected[0][1].append(values["case"])
        else:
            raise ValueError("Only architecture accepts case FILTER; build accepts crate NAME")
    if not selected:
        raise ValueError(f"Unsupported check: {name}")
    return selected


def direct_runner_commands(action, words):
    if words[:1] != ["--"]:
        raise ValueError(f"Use runner {action} -- followed by the launcher arguments")
    options = words[1:]
    if action == "rust":
        from tools.test_launchers.run_rust_tests import is_rust_test

        if not is_rust_test(options):
            raise ValueError("Use runner rust -- with cargo test, cargo nextest run or cargo llvm-cov nextest")
        return [("Rust native test cases", [sys.executable, "tools/test_launchers/run_rust_tests.py", "--", *options], {})]
    if action == "unittest":
        if not options:
            raise ValueError("Use runner unittest -- TEST_ID ...")
        if options[:1] == ["--architecture"]:
            raise ValueError("Use check architecture for architecture tests")
        return [("Python unittest cases", [sys.executable, "tools/test_launchers/run_python_unit_tests.py", *options], {})]
    if action == "python":
        if any(option == "--worker" or option.startswith("--worker=") for option in options):
            raise ValueError("Python worker mode is internal to the parallel launcher")
        return [("Parallel Python tests", [sys.executable, "tools/verify/run_tests.py", *options], {})]
    raise ValueError(f"Unsupported direct runner action: {action}")


def runner_commands(action, words, *, results_dir=None):
    from cli import keyword_values

    args = list(words)
    if action == "gui" and "--" in args:
        args.remove("--")
    if action != "gui" and any(word.startswith("-") for word in args):
        raise ValueError("Runner commands use sentence selectors")
    if action == "build":
        if args:
            raise ValueError("Runner build accepts no additional arguments")
        command = [*BUILD_INVENTORY, "--release", "-p", "cpu_tests", "--tests", "--benches"]
        return [("Build test harness targets", command, {})]
    if action == "analyze":
        if len(args) != 1:
            raise ValueError("Use runner analyze RUN_DIRECTORY")
        command = [sys.executable, "tools/verify/cpu_performance_tests.py", "analyze", args[0]]
        return [("Benchmark analysis", command, {})]
    if action == "refresh":
        if len(args) != 1:
            raise ValueError("Use runner refresh RUN_DIRECTORY")
        command = [sys.executable, "tools/verify/cpu_performance_tests.py", "refresh", args[0]]
        return [("Refresh current benchmark cases", command, {})]
    if action == "gui":
        return [("GUI inspector", ["cargo", "run", "-p", "gui", "--bin", "gui-inspector", "--", *args], {})]
    if action == "bench":
        if args == ["inventory"]:
            return [("Decoder inventory", ["cargo", "bench", "-p", "cpu_tests", "--bench",
                                            "bench_instructions", "--", "--inventory"], {})]
        selector = []
        if args and args[0] in ("case", "cases", "mnemonic", "opcode"):
            if len(args) < 2:
                raise ValueError("benchmark selector requires a value")
            selector, args = args[:2], args[2:]
        values = keyword_values(args, ("duration-ms", "series"))
        for key, value in values.items():
            if not value or any(char not in "0123456789" for char in value) or int(value) <= 0:
                raise ValueError(f"{key} must be a positive integer")
        return [("CPU benchmark", [sys.executable, "tools/verify/cpu_performance_tests.py",
                                   "measure", *selector, *args], {})]
    raise ValueError(f"Unsupported runner action: {action}")


def fps_command(action, options, results_dir=None, *, label=None):
    command = [sys.executable, "tools/verify/verify.py", SELECTED_FPS_WORKER, action, *options]
    if results_dir is not None and action in ("measure", "check"):
        command.append(str(results_dir))
    return ("Performance", [(label or f"FPS {action}", command, {})])


def select_fps_group(args, results_dir):
    from fps.selection import MIXED_LOAD_FPS, resolve_selection, select_cases

    suite, selector, platform = resolve_selection(args.target, args.group, args.platform)
    cases = select_cases(suite, selector, platform)
    labels = ", ".join(f"{case.id}/{case.platform}" for case in cases)
    label = "Mixed Load FPS" if suite == MIXED_LOAD_FPS else "FPS"
    return fps_command("check", [suite, selector or "-", platform], results_dir, label=f"{label} ({labels})")


def bench_fps(action, words, results_dir):
    from cli import keyword_values
    from fps.selection import FLOPPY_FPS, MIXED_LOAD_FPS, PLATFORMS, select_cases

    if action == "compare":
        if len(words) != 1 or not words[0].strip():
            raise ValueError("Use bench fps compare RUN_DIRECTORY")
        return fps_command(action, words)
    allowed = ("suite",) if action == "inventory" else ("suite", "group", "case", "--platform")
    values = keyword_values(words, allowed)
    if "case" in values and len(values) != 1:
        raise ValueError("An FPS case ID already selects a suite, group and platform")
    suites = {"floppy": FLOPPY_FPS, "mixed-load": MIXED_LOAD_FPS}
    suite = values.get("suite")
    if suite is not None and suite not in suites:
        raise ValueError("FPS suite must be floppy or mixed-load")
    selected_suite = suites[suite] if suite else "all"
    selector = values.get("case", values.get("group"))
    if "group" in values and selector not in ("engine", "game"):
        raise ValueError("FPS group must be engine or game")
    if "case" in values and selector in ("engine", "game"):
        raise ValueError("An FPS case ID identifies one registered case")
    platform = values.get("--platform", "all")
    if "--platform" in values and platform not in PLATFORMS[:2]:
        raise ValueError("FPS platform must be native or browser")
    cases = select_cases(selected_suite, selector, platform)
    labels = ", ".join(f"{case.id}/{case.platform}" for case in cases)
    return fps_command(action, [selected_suite, selector or "-", platform], results_dir,
                       label=f"FPS {action} ({labels})")


def bench_phases(args, results_dir):
    from cli import keyword_values

    if not args.words:
        raise ValueError("Specify a benchmark operation")
    action, *words = args.words
    if args.family == "instructions":
        if action in ("analyze", "update-current"):
            operation = "analyze" if action == "analyze" else "refresh"
            selected = runner_commands(operation, words)
        elif action == "inventory" and not words or action == "measure":
            selected = runner_commands("bench", ["inventory"] if action == "inventory" else words)
        else:
            raise ValueError("Use bench instructions inventory, measure, analyze or update-current")
        return [("Performance", selected)]
    if action not in ("compare", "inventory", "measure", "check"):
        raise ValueError("Use inventory, measure, check or compare")
    if args.family == "fps":
        return [bench_fps(action, words, results_dir)]
    if args.family == "all" and action != "measure":
        raise ValueError("Use bench all measure [case ID]")
    if action == "inventory":
        keyword_values(words, ("group",))
        if words:
            from component_performance import COMPONENTS
            if words[1] not in COMPONENTS:
                raise ValueError(f"Unknown benchmark group: {words[1]}")
    if action == "compare" and (len(words) != 1 or not words[0].strip()):
        raise ValueError("Use bench components compare RUN_DIRECTORY")
    return []


def select_phases(args, changes=(), *, results_dir=None):
    from cli import keyword_values
    if args.command in ("commit", "milestone"):
        if args.exact:
            raise ValueError("--exact requires a focused Rust or SingleStep case")
        if args.command == "milestone":
            return [
                ("Preflight", unused_commands(["public", "workspace"], results_dir)),
                ("Verification", python_commands(profile="milestone")),
                (NATIVE_APPLICATIONS, milestone_native_commands()),
                *browser_build_phases(),
                ("Browser integration", e2e_commands(BROWSER_E2E, BROWSER_E2E)),
            ]
        harness = standard_harness(REPO_ROOT)
        quality = select_quality_commands()
        build_checks = {"Clippy Invariants", *WEB_QUALITY_CHECKS}
        if args.no_coverage:
            tests = ["cargo", "nextest", "run", "--no-fail-fast", *ORDINARY_WORKSPACE_ARGS, *NEXTEST_RUN]
            rust_phase = ("Rust tests", [("All ordinary crate tests", tests, {})])
        else:
            rust_phase = ("Coverage", select_coverage_commands())
        return [
            ("Preflight", [item for item in quality if item[0] not in build_checks]),
            ("Build checks", [item for item in quality if item[0] in build_checks]),
            rust_phase,
            ("Verification", [*harness, full_singlestep(), *python_commands(profile="commit")]),
        ]
    if args.command == "check":
        if args.exact:
            raise ValueError("--exact requires a focused Rust or SingleStep case")
        if args.name == "semantic-sync":
            if args.words:
                raise ValueError("Use check semantic-sync without selectors")
            return [("Diagnostics", [("Semantic consistency",
                     [sys.executable, "tools/verify/audit_semantic_sync.py", "--semantic-sync"], {})])]
        name = "build" if args.name == "compile" else args.name
        selected = check_commands(name, args.words, results_dir)
    elif args.command == "coverage":
        if args.exact or args.words[0] not in ("export", "report"):
            raise ValueError("Use coverage export RUN_DIR or coverage report RUN_DIR [crate NAME]")
        return [coverage_selection(args.words)]
    elif args.command == "bench":
        if args.exact:
            raise ValueError("Benchmarks select an exact case with case ID")
        return bench_phases(args, results_dir)
    elif args.command == "runner":
        if args.exact:
            raise ValueError("--exact requires a focused Rust or SingleStep case")
        if args.action in ("rust", "unittest", "python"):
            selected = direct_runner_commands(args.action, args.words)
        else:
            selected = runner_commands(args.action, args.words, results_dir=results_dir)
    elif args.kind == "fps":
        if args.exact:
            raise ValueError("--exact requires a focused Rust or SingleStep case")
        return [select_fps_group(args, results_dir)]
    elif args.kind == "coverage":
        if args.exact:
            raise ValueError("Coverage measures all ordinary tests of the selected packages; --exact is unsupported")
        return [coverage_selection(args.words)]
    elif args.kind == "e2e":
        if args.exact:
            raise ValueError("Select an exact end-to-end case by its case ID")
        return e2e_phases(args)
    elif args.kind == "rust":
        if args.exact and not all(word in args.words for word in ("crate", "suite", "case")):
            raise ValueError("--exact requires test rust crate NAME suite NAME case NAME")
        if args.words[-1:] == ["--coverage"]:
            if args.exact:
                raise ValueError("Coverage does not accept a case filter")
            return [coverage_selection(args.words[:-1])]
        selected = rust_commands(args.words, exact=args.exact, tool_args=args.tool_args, results_dir=results_dir)
    elif args.kind in ("runner", "cpu"):
        if args.kind == "cpu" and args.words[0] != "singlestep":
            raise ValueError("CPU tests select singlestep")
        if args.exact and (not args.words or args.words[0] != "singlestep" or "case" not in args.words):
            raise ValueError("--exact requires test runner singlestep case NAME")
        selected = harness_commands(args.words, exact=args.exact)
    else:
        if args.exact:
            raise ValueError("--exact requires a focused Rust or SingleStep case")
        words = [] if args.words == ["changed"] else args.words
        values = keyword_values(words, ("directory", "file", "case"))
        if values and "directory" not in values:
            raise ValueError("Focused Python selection requires directory PATH")
        selected = python_commands(values.get("directory"), values.get("file"), values.get("case"),
                                   changes=changes if args.words == ["changed"] else None,
                                   tool_args=args.tool_args)
    return [("Diagnostics", selected)]

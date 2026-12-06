"""Sentence-style command grammar; execution settings are shared options."""
import argparse

from fps.selection import GROUPS, PLATFORMS, SUITES


COMMAND_TREE = """Command tree (run from the repository root):
  python tools/verify/verify.py
  ├─ commit [--no-coverage] [--ordinary-only | --performance-only]
  ├─ milestone
  ├─ test
  │  ├─ rust
  │  │  ├─ [unit|integration|all|workspace]
  │  │  └─ crate NAME [suite NAME] [case FILTER]
  │  ├─ coverage crate NAME|workspace
  │  ├─ coverage export RUN_DIRECTORY
  │  ├─ coverage report RUN_DIRECTORY [crate NAME]
  │  ├─ browser [all|save-exchange|disk-write-back|worker-runtime]
  │  ├─ desktop [all|APP-01|APP-02|EXT-06]
  │  ├─ python [directory PATH [file PATTERN] [case FILTER]]
  │  ├─ fps (mixed_load_fps|floppy_fps|all|CASE-ID) (engine|game|all) [--platform native|browser|all]
  │  └─ runner
  │     ├─ [standard|silicon]
  │     └─ singlestep [case FILTER] [profile test|verification|release] [full|sample N]
  ├─ check
  │  ├─ all
  │  ├─ frontmatter
  │  ├─ architecture [case FILTER]
  │  ├─ english [files PATH... | removals PATH]
  │  ├─ code
  │  ├─ hardware
  │  ├─ formatting
  │  ├─ clippy
  │  ├─ web
  │  ├─ unused dependencies [crate NAME]
  │  ├─ unused public crate NAME|workspace
  │  └─ build [crate NAME]
  └─ runner
     ├─ build
     ├─ bench [case ID|cases FILE|mnemonic NAME|opcode XXXX] [duration-ms N] [series N]
     ├─ bench components [all|component NAME|case ID] [duration-ms N] [series N]
     ├─ bench components inventory
     ├─ bench components check [reference FILE [case ID]...]
     ├─ bench components compare reference FILE attempts FILE [report FILE]
     ├─ bench final-performance [case ID]
     ├─ bench fps (mixed_load_fps|floppy_fps|all|CASE-ID) (engine|game|all) [--platform native|browser|all]
     ├─ rust -- cargo OPTIONS
     ├─ unittest -- OPTIONS
     ├─ python -- OPTIONS
     ├─ kickstart copy PATH
     ├─ gui -- OPTIONS
     ├─ analyze RUN_DIRECTORY
     └─ refresh RUN_DIRECTORY

The test rust, test runner and runner bench branches also accept no selector.
Component names are cpu, agnus, denise and machine_loop.
Component measurement defaults to all cases, three series of at least 100 ms each.
The focused component check uses its historical reference by default.
Runner bench fps and test fps accept the same selectors.
Execution options: --plan, --log-level full|warn|error and --results-dir PATH
may appear anywhere among sentence selectors. --exact requires crate NAME,
suite NAME and case NAME for Rust, or case NAME for SingleStep groups.
Split commit invocations require --results-dir PATH. Finalize after the selected
workflow's other checks and reviews. Only --performance-only accepts
--reuse-performance REPORT. A standalone commit collects fresh results.
Use -- to pass options to runner gui, rust, unittest or python.
"""


EXAMPLES = """Examples (run from the repository root):
  python tools/verify/verify.py commit
  python tools/verify/verify.py commit --no-coverage
  python tools/verify/verify.py commit --no-coverage --ordinary-only --results-dir .agent/tmp/review
  python tools/verify/verify.py commit --no-coverage --performance-only --results-dir .agent/tmp/review
  python tools/verify/verify.py milestone --plan
  python tools/verify/verify.py test rust crate cpu
  python tools/verify/verify.py test coverage crate cpu
  python tools/verify/verify.py test rust crate test_runner suite test_singlestep case test_sub
  python tools/verify/verify.py test python directory tools/bootstrap/tests
  python tools/verify/verify.py test python
  python tools/verify/verify.py runner bench fps mixed_load_fps all
  python tools/verify/verify.py runner bench fps FL-FPS-08 game
  python tools/verify/verify.py test fps FL-FPS-08 game
  python tools/verify/verify.py runner bench components all
  python tools/verify/verify.py runner bench components case CIA-01-cascade duration-ms 100 series 3
  python tools/verify/verify.py runner bench components check
  python tools/verify/verify.py runner bench final-performance --results-dir .agent/tmp/calibration
  python tools/verify/verify.py test runner singlestep full
  python tools/verify/verify.py test runner singlestep case test_add_b sample 500
  python tools/verify/verify.py test runner singlestep case test_add_b --exact sample 5 --results-dir .agent/tmp/experiments/add
  python tools/verify/verify.py check architecture case test_file_size_limits
  python tools/verify/verify.py check english removals .agent/tmp/proposal.json
  python tools/verify/verify.py check unused dependencies
  python tools/verify/verify.py check unused dependencies crate cpu
  python tools/verify/verify.py check unused public crate cpu
  python tools/verify/verify.py runner bench inventory
  python tools/verify/verify.py runner bench case add/add_w_d1_d0 duration-ms 50 series 1
  python tools/verify/verify.py runner bench cases .agent/tmp/benchmark_cases.txt
  python tools/verify/verify.py runner refresh benchmarks/results/<run-id>
  python tools/verify/verify.py runner bench mnemonic ADD

Commit runs the quality checks, production WebAssembly build, ordinary workspace
Rust tests and standard harness tests. Bare commit measures Rust coverage.
Commit --no-coverage runs the same Rust tests in the ordinary build. Both forms
run the Artifact report, Verification CLI and Workflow capture contracts. After
every ordinary prerequisite and benchmark preparation passes, they run all FPS
and component cases in order, one at a time. Use --plan to preview the selection
without running checks or writing reports. Select a suite or case ID and an
engine, game or all group. The floppy_fps suite defaults to native. The other
suites default to both platforms. Each MX-FPS or FL-FPS case ID selects one platform.
Use the test or check commands to run focused diagnostics. Test coverage measures
an ordinary package or the ordinary workspace without completion gates.
Without directory selectors, test python selects from all ten registered suites
by changed tool inputs. Explicit directory selection runs that suite even on a
clean tree.
Use test runner singlestep full for full CPU vectors. Milestone scans the
workspace for potentially unused public Rust functions, followed by the
Bootstrap, Graphify, Conversion, HTML conversion, PDF conversion, Book review
and RAG MCP contracts. On Windows, APP-01 Workbench, APP-02 X-Copy DOSCOPY with
Verify, and EXT-06 Vigilante follow in that order. The milestone then builds the
production WebAssembly application and, after a successful build, runs the
Chromium save exchange, disk write-back and worker runtime tests.
Runner bench final-performance collects calibration evidence in a fresh run
directory. A successful diagnostic does not establish performance acceptance.
The full English scan runs through check english. The removals selector checks
a proposed batch without writing vocabulary. Standalone English checks print the
path to each available scan report and return 0 for a pass, including a scan with
removal candidates only, 1 for unknown words or rejected removals, and 2 for an
operational error. Check all uses aggregate pass or fail.
"""


def keyword_values(words, allowed):
    """Read unique keyword/value pairs without silently ignoring unknown words."""
    result = {}
    if len(words) % 2:
        raise ValueError("Expected keyword/value pairs: " + ", ".join(allowed))
    for key, value in zip(words[::2], words[1::2]):
        if key not in allowed or key in result:
            raise ValueError(f"Unknown or repeated selector: {key}")
        if not value.strip():
            raise ValueError(f"Empty value for {key}")
        result[key] = value
    return result


def parser():
    root = argparse.ArgumentParser(description="Repository verification and diagnostics.",
                                   epilog=COMMAND_TREE + "\n" + EXAMPLES,
                                   formatter_class=argparse.RawDescriptionHelpFormatter)
    root.add_argument("--plan", action="store_true", help="Preview commands without executing them")
    root.add_argument("--log-level", choices=("full", "warn", "error"), default="warn",
                      help="Child output detail; every run saves full logs")
    root.add_argument("--results-dir", metavar="PATH",
                      help="Store verifier logs and selected test and benchmark reports under PATH")
    root.add_argument("--exact", action="store_true",
                      help="Match one Rust suite test or SingleStep group exactly")
    commands = root.add_subparsers(dest="command", required=True)
    commit = commands.add_parser("commit", help="Run the commit completion profile")
    commit.add_argument("--no-coverage", action="store_true",
                        help="Run ordinary workspace Rust tests without coverage")
    stage = commit.add_mutually_exclusive_group()
    stage.add_argument("--ordinary-only", action="store_true",
                       help="Record ordinary checks and leave performance pending")
    stage.add_argument("--performance-only", action="store_true",
                       help="Use retained ordinary results and finalize performance")
    commit.add_argument("--reuse-performance", metavar="REPORT",
                        help="Revalidate compatible observations from an earlier performance report")
    commands.add_parser("milestone", help="Run the milestone completion profile")
    tests = commands.add_parser("test", help="Run focused Rust, Python, harness, browser, desktop or FPS tests")
    kinds = tests.add_subparsers(dest="kind", required=True)
    rust = kinds.add_parser("rust", help="[unit|integration|all|workspace] or crate NAME [suite NAME] [case FILTER]")
    rust.add_argument("words", nargs="*", metavar="SELECTOR")
    coverage = kinds.add_parser("coverage", help="Measure ordinary tests or process a saved coverage run")
    coverage.add_argument("words", nargs="+", metavar="SELECTOR")
    browser = kinds.add_parser("browser", help="Run browser integration cases")
    browser.add_argument("words", nargs="?", default="all",
                         choices=("all", "save-exchange", "disk-write-back", "worker-runtime"))
    desktop = kinds.add_parser("desktop", help="Run Windows desktop application cases")
    desktop.add_argument("words", nargs="?", default="all",
                         choices=("all", "APP-01", "APP-02", "EXT-06"))
    python = kinds.add_parser("python", help="Changed tool contracts or directory PATH [file PATTERN] [case FILTER]")
    python.add_argument("words", nargs="*", metavar="SELECTOR")
    fps = kinds.add_parser("fps", help="Measure and compare release Mixed Load FPS or floppy cases")
    fps.add_argument("target", metavar="{" + ",".join((*SUITES, "CASE-ID")) + "}",
                     type=lambda name: {"mixed_scenes": "mixed_load_fps", "mixed-scene": "mixed_load_fps",
                                        "floppy": "floppy_fps"}.get(name, name),
                     help="Suite or platform-specific MX-FPS or FL-FPS case ID. "
                          "The earlier mixed_scenes, mixed-scene and floppy names also work.")
    fps.add_argument("group", choices=(*GROUPS, "all"), help="Case group to measure")
    fps.add_argument("--platform", choices=PLATFORMS,
                     type=lambda name: {"wasm": "browser", "both": "all"}.get(name, name),
                     help="For a case ID, choose its platform or all. The earlier wasm and both names also work.")
    runner = kinds.add_parser("runner", help="Standard and SingleStep harness tests")
    runner.add_argument("words", nargs="*", metavar="SELECTOR")
    checks = commands.add_parser("check", help="Run an individual quality or compilation check")
    checks.add_argument("name", choices=("all", "frontmatter", "architecture", "english", "code", "hardware",
                                         "formatting", "clippy", "web", "unused", "build"))
    checks.add_argument("words", nargs="*", metavar="SELECTOR")
    runs = commands.add_parser("runner", help="Benchmarks, diagnostic test launchers, reports and GUI captures")
    runs.add_argument("action", choices=("build", "bench", "gui", "analyze", "refresh",
                                         "rust", "unittest", "python", "kickstart"))
    runs.add_argument("words", nargs=argparse.REMAINDER)
    return root


def parse_args(argv):
    root = parser()
    if not argv:
        root.print_help()
        return root, None
    # Strip common options before parsing the sentence, including after subcommands.
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--plan", action="store_true")
    common.add_argument("--log-level", choices=("full", "warn", "error"))
    common.add_argument("--results-dir")
    common.add_argument("--exact", action="store_true")
    separator = argv.index("--") if "--" in argv else len(argv)
    settings, words = common.parse_known_args(argv[:separator])
    if words[:3] == ["runner", "bench", "fps"]:
        words = ["test", "fps", *words[3:]]
    if words and words[0] in ("commit", "milestone") and any(
        word == "singlestep" and previous != "--reuse-performance" for previous, word in zip(words, words[1:])
    ):
        root.error("Run full CPU vectors with test runner singlestep full.")
    args = root.parse_args(words + argv[separator:])
    if args.command == "commit":
        if (args.ordinary_only or args.performance_only) and not settings.results_dir:
            root.error("Split commit invocations require --results-dir PATH.")
        if args.reuse_performance and not args.performance_only:
            root.error("--reuse-performance requires commit --performance-only.")
    if (args.command == "runner" and args.action in ("rust", "unittest", "python")
            and words == ["runner", args.action] and separator < len(argv)):
        args.words = argv[separator:]
    report = args.command == "runner" and (
        args.action in ("analyze", "refresh", "rust", "unittest", "python", "kickstart")
        or args.action == "bench" and args.words[:1] == ["components"]
    )
    args.plan = settings.plan
    args.log_level = settings.log_level or ("full" if report else "warn")
    args.results_dir = settings.results_dir
    args.exact = settings.exact
    return root, args

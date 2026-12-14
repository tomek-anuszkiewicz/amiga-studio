"""Sentence-style command grammar; execution settings are shared options."""
import argparse

from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
from fps.selection import GROUPS, PLATFORMS, SUITES


COMMIT_REPORT_OPTIONS = ("--reuse-performance", "--recheck-pgo", "--verify-pgo")


COMMAND_TREE = """Command tree (run from the repository root):
  python tools/verify/verify.py
  ├─ commit [--no-coverage] [--ordinary-only | --performance-only]
  │  └─ --performance-only [--reuse-performance REPORT | --recheck-pgo REPORT | --verify-pgo REPORT]
  ├─ milestone
  ├─ test
  │  ├─ rust workspace [--coverage]
  │  ├─ rust crate NAME [--coverage]
  │  ├─ rust crate NAME [suite NAME] [case FILTER] [-- [CARGO_ARGS] [-- TEST_ARGS]]
  │  ├─ python [changed]
  │  ├─ python directory PATH [file PATTERN] [case FILTER] [-- UNITTEST_ARGS]
  │  ├─ cpu singlestep [case FILTER] [profile PROFILE] [full]
  │  ├─ e2e inventory [--group native|browser]
  │  ├─ e2e run [case ID] [--group native|browser]
  │  └─ fps SUITE_OR_CASE (engine|game|all) [--platform native|browser|all]
  ├─ coverage export RUN_DIRECTORY
  ├─ coverage report RUN_DIRECTORY [crate NAME]
  ├─ check
  │  ├─ all | formatting | clippy | semantic-sync | web | hardware | code | frontmatter
  │  ├─ compile [crate NAME]
  │  ├─ architecture [case FILTER]
  │  ├─ english [files PATH... | removals PATH]
  │  ├─ unused dependencies [crate NAME]
  │  └─ unused public crate NAME|workspace
  ├─ bench
  │  ├─ fps inventory [suite floppy|mixed-load]
  │  ├─ fps measure|check [suite floppy|mixed-load] [group engine|game] [--platform native|browser]
  │  ├─ fps measure|check case ID
  │  ├─ fps compare RUN_DIRECTORY
  │  ├─ components inventory [group NAME]
  │  ├─ components measure|check [group NAME | case ID]
  │  ├─ components compare RUN_DIRECTORY
  │  ├─ instructions inventory
  │  ├─ instructions measure [case ID | cases FILE | mnemonic NAME | opcode XXXX] [duration-ms N] [series N]
  │  ├─ instructions analyze|update-current RUN_DIRECTORY
  │  └─ all measure [case ID]
  └─ runner
     ├─ build
     ├─ rust -- cargo OPTIONS
     ├─ unittest -- OPTIONS
     ├─ python -- OPTIONS
     └─ gui -- OPTIONS

Execution options: --plan, --log-level full|warn|error and --results-dir PATH.
--exact requires a Rust crate, suite and case, or a SingleStep case.
Split commit invocations require --results-dir PATH. The report options require
--performance-only.
"""

EXAMPLES = """Examples (run from the repository root):
  python tools/verify/verify.py commit
  python tools/verify/verify.py commit --no-coverage --ordinary-only --results-dir .agent/tmp/review
  python tools/verify/verify.py commit --no-coverage --performance-only --results-dir .agent/tmp/review
  python tools/verify/verify.py milestone --plan
  python tools/verify/verify.py test rust workspace
  python tools/verify/verify.py test rust crate cpu --coverage
  python tools/verify/verify.py test rust crate cpu_tests suite test_singlestep case test_sub
  python tools/verify/verify.py test rust crate gui suite test_player_workflow -- --release -- --nocapture
  python tools/verify/verify.py test python changed
  python tools/verify/verify.py test python directory tools/bootstrap/tests -- -v
  python tools/verify/verify.py test e2e inventory
  python tools/verify/verify.py test e2e run case EXT-06
  python tools/verify/verify.py bench fps measure suite mixed-load
  python tools/verify/verify.py bench fps check case FL-FPS-08
  python tools/verify/verify.py bench components inventory
  python tools/verify/verify.py bench components measure case CIA-01-cascade
  python tools/verify/verify.py bench components check
  python tools/verify/verify.py test cpu singlestep full
  python tools/verify/verify.py test cpu singlestep case test_add_b --exact
  python tools/verify/verify.py check architecture case test_file_size_limits
  python tools/verify/verify.py check english removals .agent/tmp/proposal.json
  python tools/verify/verify.py check unused dependencies
  python tools/verify/verify.py check unused dependencies crate cpu
  python tools/verify/verify.py check unused public crate cpu
  python tools/verify/verify.py bench instructions inventory
  python tools/verify/verify.py bench instructions measure case add/add_w_d1_d0 duration-ms 50 series 1
  python tools/verify/verify.py bench instructions update-current benchmarks/results/<run-id>

Commit runs quality checks, the production browser build, ordinary workspace
Rust tests, the standard CPU harness, one exhaustive SingleStep run and the
registered commit Python suites. After ordinary checks pass, it verifies the
FPS and component cases in order. Benchmark failures and unverified cases
fail the profile. Later independent cases still run.

Use test python for all registered tool suites or test python changed to
choose suites from changed inputs. Coverage measures ordinary Rust tests.
Workspace and crate diagnostics use Nextest for ordinary Rust tests and Cargo for
eligible doctests. test rust workspace includes an exhaustive SingleStep run.

Milestone scans the workspace for potentially unused public Rust functions, then
runs the Bootstrap, Graphify, Conversion, HTML conversion, PDF conversion, Book
review and RAG MCP contracts. On Windows it runs Workbench, X-Copy and Vigilante.
The milestone builds both browser distributions and runs the two integration
cases in visible Chromium.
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
    retained = commit.add_mutually_exclusive_group()
    retained.add_argument("--reuse-performance", metavar="REPORT",
                          help="Revalidate compatible observations from an earlier performance report")
    retained.add_argument("--recheck-pgo", metavar="REPORT",
                          help="Train or reuse a provisional native profile and diagnose only the reported native slowdowns")
    retained.add_argument("--verify-pgo", metavar="REPORT",
                          help="Verify the full selection with the retained provisional native profile")
    commands.add_parser("milestone", help="Run the milestone completion profile")
    tests = commands.add_parser("test", help="Run focused Rust, Python, harness, browser, native or FPS tests")
    kinds = tests.add_subparsers(dest="kind", required=True)
    rust = kinds.add_parser("rust", help="[unit|integration|all|workspace] or crate NAME [suite NAME] [case FILTER]")
    rust.add_argument("words", nargs="*", metavar="SELECTOR")
    rust.add_argument("--coverage", action="store_true", help="Measure the ordinary test selection")
    coverage = kinds.add_parser("coverage", help="Measure ordinary tests or process a saved coverage run")
    coverage.add_argument("words", nargs="+", metavar="SELECTOR")
    e2e = kinds.add_parser("e2e", help="List or run end-to-end cases")
    e2e.add_argument("action", choices=("inventory", "run"))
    e2e.add_argument("--group", choices=("native", "browser"))
    e2e.add_argument("words", nargs="*", metavar="SELECTOR")
    python = kinds.add_parser("python", help="Changed tool contracts or directory PATH [file PATTERN] [case FILTER]")
    python.add_argument("words", nargs="*", metavar="SELECTOR")
    fps = kinds.add_parser("fps", help="Measure and compare release Mixed Load FPS or floppy cases")
    fps.add_argument("target", metavar="{" + ",".join((*SUITES, "CASE-ID")) + "}",
                     type=lambda name: "floppy_fps" if name == "floppy" else name,
                     help="Suite or platform-specific MX-FPS or FL-FPS case ID. "
                          "The floppy alias selects floppy_fps.")
    fps.add_argument("group", choices=(*GROUPS, "all"), help="Case group to measure")
    fps.add_argument("--platform", choices=PLATFORMS,
                     type=lambda name: {"wasm": "browser", "both": "all"}.get(name, name),
                     help="For a case ID, choose its platform or all. The earlier wasm and both names also work.")
    cpu = kinds.add_parser("cpu", help="Run the CPU vector harness")
    cpu.add_argument("words", nargs="+", metavar="SELECTOR")
    runner = kinds.add_parser("runner", help="Standard and SingleStep harness tests")
    runner.add_argument("words", nargs="*", metavar="SELECTOR")
    reports = commands.add_parser("coverage", help="Export or report saved coverage")
    reports.add_argument("words", nargs="+", metavar="SELECTOR")
    checks = commands.add_parser("check", help="Run an individual quality or compilation check")
    checks.add_argument("name", choices=("all", "frontmatter", "architecture", "english", "code", "hardware",
                                         "formatting", "clippy", "web", "unused", "build", "compile", "semantic-sync"))
    checks.add_argument("words", nargs="*", metavar="SELECTOR")
    bench = commands.add_parser("bench", help="List, measure or compare benchmarks")
    bench.add_argument("family", choices=("fps", "components", "instructions", "all"))
    bench.add_argument("words", nargs=argparse.REMAINDER)
    runs = commands.add_parser("runner", help="Benchmarks, diagnostic test launchers, reports and GUI captures")
    runs.add_argument("action", choices=("build", "bench", "gui", "analyze", "refresh",
                                         "rust", "unittest", "python"))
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
        word == "singlestep" and previous not in COMMIT_REPORT_OPTIONS for previous, word in zip(words, words[1:])
    ):
        root.error("Run full CPU vectors with test cpu singlestep full.")
    focused_test = words[:2] in (["test", "rust"], ["test", "python"])
    args = root.parse_args(words if focused_test else words + argv[separator:])
    args.tool_args = argv[separator + 1:] if focused_test else []
    if words[:2] == ["test", "rust"] and args.coverage:
        if separator < len(argv):
            root.error("--coverage requires a whole package or workspace.")
        args.words.append("--coverage")
    if focused_test and separator < len(argv):
        allowed = ("crate" if args.kind == "rust" else "directory")
        if not args.words or args.words[0] != allowed or not args.tool_args:
            root.error(f"Pass tool arguments after -- with test {args.kind} {allowed}.")
    if args.command == "commit":
        if (args.ordinary_only or args.performance_only) and not settings.results_dir:
            root.error("Split commit invocations require --results-dir PATH.")
        for option in COMMIT_REPORT_OPTIONS:
            if getattr(args, option[2:].replace("-", "_")) and not args.performance_only:
                root.error(f"{option} requires commit --performance-only.")
    if (args.command == "runner" and args.action in ("rust", "unittest", "python")
            and words == ["runner", args.action] and separator < len(argv)):
        args.words = argv[separator:]
    report = args.command == "runner" and (
        args.action in ("analyze", "refresh", "rust", "unittest", "python")
        or args.action == "bench" and args.words[:1] == ["components"]
    )
    report = report or args.command == "bench" and args.words[:1] == ["inventory"]
    args.plan = settings.plan
    args.log_level = settings.log_level or ("full" if report else "warn")
    args.results_dir = settings.results_dir
    args.exact = settings.exact
    return root, args

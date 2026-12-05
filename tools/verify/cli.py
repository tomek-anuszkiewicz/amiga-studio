"""Sentence-style command grammar; execution settings are shared options."""
import argparse

from fps.selection import GROUPS, PLATFORMS, SUITES


COMMAND_TREE = """Command tree (run from the repository root):
  python tools/verify/verify.py
  ├─ commit [--no-coverage]
  ├─ milestone [singlestep]
  ├─ test
  │  ├─ rust
  │  │  ├─ [unit|integration|all|workspace]
  │  │  └─ crate NAME [suite NAME] [case FILTER]
  │  ├─ coverage crate NAME|workspace
  │  ├─ python [directory PATH [file PATTERN] [case FILTER]]
  │  ├─ fps (mixed_load_fps|floppy_fps|all|CASE-ID) (engine|game|all) [--platform native|browser|all]
  │  └─ runner
  │     ├─ [standard|silicon]
  │     └─ singlestep [case FILTER] [full|sample N]
  ├─ check
  │  ├─ all
  │  ├─ architecture [case FILTER]
  │  ├─ english [files PATH... | removals PATH]
  │  ├─ code
  │  ├─ hardware
  │  ├─ formatting
  │  ├─ clippy
  │  ├─ web
  │  ├─ unused dependencies [crate NAME]
  │  ├─ unused public crate NAME
  │  └─ build [crate NAME]
  └─ runner
     ├─ build
     ├─ bench [case ID|cases FILE|mnemonic NAME|opcode XXXX] [duration-ms N] [series N]
     ├─ gui -- OPTIONS
     ├─ analyze RUN_DIRECTORY
     └─ refresh RUN_DIRECTORY

The test rust, test runner and runner bench branches also accept no selector.
The unused public check looks for candidate unused public functions in one package.
Execution options: --plan, --log-level full|warn|error and --results-dir PATH
may appear anywhere among sentence selectors. --exact requires crate NAME,
suite NAME and case NAME for Rust, or case NAME for SingleStep groups.
Profiles execute their selected checks on each invocation. --results-dir chooses output locations.
Only runner gui uses -- to pass native program options.
"""


EXAMPLES = """Examples (run from the repository root):
  python tools/verify/verify.py commit
  python tools/verify/verify.py commit --no-coverage
  python tools/verify/verify.py milestone --plan
  python tools/verify/verify.py test rust crate cpu
  python tools/verify/verify.py test coverage crate cpu
  python tools/verify/verify.py test rust crate test_runner suite test_singlestep case test_sub
  python tools/verify/verify.py test python directory tools/bootstrap/tests
  python tools/verify/verify.py test python
  python tools/verify/verify.py test fps mixed_load_fps all
  python tools/verify/verify.py test fps FL-FPS-08 game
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
run the Artifact report, Verification CLI and Workflow capture contracts before
the two Mixed Load FPS and five native floppy engine cases. The Mixed Load FPS
browser worker runs headless. Use --plan to preview the profile selection
without running checks or writing reports. Select a suite or case ID and an
engine, game or all group. The floppy_fps suite defaults to native. The other
suites default to both platforms. Each MX-FPS or FL-FPS case ID selects one platform.
Use the test or check commands to run focused diagnostics. Test coverage measures
an ordinary package or the ordinary workspace without completion gates.
Without directory selectors, test python selects from all ten registered suites
by changed tool inputs. Explicit directory selection runs that suite even on a
clean tree.
Commit excludes full SingleStep. Milestone scans the workspace for potentially
unused public Rust functions before running full SingleStepTests, followed by the
Bootstrap, Graphify, Conversion, HTML conversion, PDF conversion, Book review
and RAG MCP contracts. On Windows, APP-01 Workbench, APP-02 X-Copy DOSCOPY with
Verify, and EXT-06 Vigilante follow in that order. The milestone then builds the
production WebAssembly application and, after a successful build, runs the
Chromium save exchange, disk write-back and worker runtime tests. The milestone
ends with two Mixed Load FPS and two native floppy Game cases, which require
a compatible benchmark host and foreground access.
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
                      help="Store verifier logs and SingleStep, FPS and public probe reports under PATH")
    root.add_argument("--exact", action="store_true",
                      help="Match one Rust suite test or SingleStep group exactly")
    commands = root.add_subparsers(dest="command", required=True)
    for name in ("commit", "milestone"):
        leaf = commands.add_parser(name, help=f"Run the {name} completion profile")
        if name == "milestone":
            leaf.add_argument("sets", nargs="*", metavar="singlestep")
        else:
            leaf.set_defaults(sets=[])
            leaf.add_argument("--no-coverage", action="store_true",
                              help="Run ordinary workspace Rust tests without coverage")
    tests = commands.add_parser("test", help="Run focused Rust, Python, harness or FPS tests")
    kinds = tests.add_subparsers(dest="kind", required=True)
    rust = kinds.add_parser("rust", help="[unit|integration|all|workspace] or crate NAME [suite NAME] [case FILTER]")
    rust.add_argument("words", nargs="*", metavar="SELECTOR")
    coverage = kinds.add_parser("coverage", help="Measure ordinary tests: crate NAME or workspace")
    coverage.add_argument("words", nargs="+", metavar="SELECTOR")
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
    runner = kinds.add_parser("runner", help="[standard|silicon|singlestep] [case FILTER] [sample N|full]")
    runner.add_argument("words", nargs="*", metavar="SELECTOR")
    checks = commands.add_parser("check", help="Run an individual quality or compilation check")
    checks.add_argument("name", choices=("all", "architecture", "english", "code", "hardware",
                                         "formatting", "clippy", "web", "unused", "build"))
    checks.add_argument("words", nargs="*", metavar="SELECTOR")
    runs = commands.add_parser("runner", help="Reports, CPU benchmarks and GUI captures")
    runs.add_argument("action", choices=("build", "bench", "gui", "analyze", "refresh"))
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
    args = root.parse_args(words + argv[separator:])
    report = args.command == "runner" and args.action in ("analyze", "refresh")
    args.plan = settings.plan
    args.log_level = settings.log_level or ("full" if report else "warn")
    args.results_dir = settings.results_dir
    args.exact = settings.exact
    return root, args

# Repository Verification Reference

This reference lists the test commands and explains how the verifier selects
checks and reports their results. The [testing overview](../../docs/testing.md)
explains what each kind of test can establish. Run commands from the repository root. To list every command, invoke
`python tools/verify/verify.py` without arguments or with `--help`. To preview
the commands for a selection, use `--plan`.

## Command syntax

From the selected checkout, run `python tools/verify/verify.py` followed by
one of the command forms below. The installation provides no short `verify`
alias. Quote values containing spaces. Use each selection keyword at most once.
A component performance check with a custom reference accepts one `case ID`
pair per selected case. The verifier rejects unknown or incomplete command forms
before running checks.

Benchmark case IDs select exact entries. The test `case` selector looks for a
substring in the name, including in qualified Python test names. To match the complete name for a focused Rust or SingleStep
`case`, use `--exact`. For an ordinary Rust test whose libtest name includes a
module path, supply that full name. See the [case reporting instructions](#case-reports)
for associating a report with a task execution.

| Sentence | Scope |
| --- | --- |
| `commit [--no-coverage]` | Quality and build checks, ordinary workspace tests with coverage by default, standard harness, three Python tool suites, two uncapped Mixed Load FPS engine cases, five windowless floppy FPS cases and one CPU component performance case |
| `milestone [singlestep]` | Workspace public function scan, full SingleStep, seven Python tool suites, Windows floppy applications, browser integration, two Mixed Load FPS Game cases and two floppy Game FPS cases |
| `runner bench fps SUITE GROUP [--platform PLATFORM]` | Select `mixed_load_fps`, `floppy_fps` or `all`, then `engine`, `game` or `all`. The platform defaults to `native` for `floppy_fps` and `all` for the other suite selectors. |
| `runner bench fps CASE-ID GROUP [--platform PLATFORM]` | Select a case in `engine`, `game` or `all`. The platform defaults to every platform available for that case. The `test fps` forms accept the same selectors. |
| `test rust [unit\|integration\|all\|workspace]` | Diagnostic tiers; default is unit plus integration; workspace excludes test_runner |
| `test rust crate NAME [suite NAME] [case FILTER]` | One Cargo package, optionally one integration target and filter |
| `test coverage crate NAME` | All ordinary tests of one package with detailed coverage; excludes test_runner |
| `test coverage workspace` | All ordinary workspace tests with detailed coverage; excludes test_runner |
| `test coverage export RUN_DIRECTORY` | Export coverage from the raw profiles of a saved run |
| `test coverage report RUN_DIRECTORY [crate NAME]` | Build coverage reports from the saved export, using the saved scope when omitted |
| `test browser [all\|disk-write-back\|worker-runtime]` | Build the browser application and run all or one integration suite |
| `test desktop [all\|APP-01\|APP-02\|EXT-06]` | Run all or one of the Windows desktop application cases with the milestone settings |
| `test python` | Tool contracts affected by changed owning inputs and shared dependencies |
| `test python directory PATH [file PATTERN] [case FILTER]` | One Python test directory and optional discovery filters |
| `test runner [standard\|silicon]` | The default `standard` runs the explicit `test_*.rs` integration targets in `crates/test_runner/tests/` except `test_singlestep`. `silicon` runs full SingleStep. |
| `test runner singlestep [case FILTER] [profile PROFILE] [full\|sample N]` | Run all vectors by default. Profiles are `test`, `verification` (default) and `release`. |
| `check all` | Full English scan and the commit quality and build gates |
| `check frontmatter` | Check Obsidian document metadata |
| `check architecture [case FILTER]` | Python repository architecture checks; no Rust compilation |
| `check english [files PATH...]` | Full or selected-file English scan with a vocabulary report |
| `check english removals PATH` | Read-only validation of the combined effect of the proposed removals |
| `check code\|hardware\|formatting\|clippy` | One quality gate |
| `check build [crate NAME]` | Cargo compilation check; workspace by default |
| `check web` | Build the browser application through Trunk and nightly; Cargo lint warnings fail |
| `check unused dependencies` | Check dependency declarations in all workspace packages |
| `check unused dependencies crate NAME` | Check dependency declarations in one workspace package |
| `check unused public crate NAME` | Find candidate unused public functions in one workspace package |
| `check unused public workspace` | Run the milestone scan for candidate unused public functions across the workspace |
| `runner build` | Compile release test and benchmark targets without running them |
| `runner bench [case ID\|mnemonic NAME\|opcode XXXX] [duration-ms N] [series N]` | Measure the CPU instruction benchmark catalog |
| `runner bench components [all\|component NAME\|case ID] [duration-ms N] [series N]` | Measure all, one component, or one exact case in the component catalog |
| `runner bench components inventory` | List the component groups and their case IDs |
| `runner bench components check [reference FILE [case ID]...]` | Apply the component performance check using the approved commit reference by default |
| `runner bench components compare reference FILE attempts FILE [report FILE]` | Compare saved measurements with a reference |
| `runner rust -- cargo OPTIONS` | Run a native Cargo test or Nextest command with case reporting |
| `runner unittest -- OPTIONS` | Run Python unittest with native discovery options or explicit unittest IDs |
| `runner python -- OPTIONS` | Run the parallel Python launcher with native options for scheduling, exact IDs and JSON reports |
| `runner kickstart copy PATH` | Verify the Kickstart 1.3 fixture and copy it to a new file |
| `runner gui -- OPTIONS` | GUI inspector capture |
| `runner analyze RUN_DIRECTORY` | Regenerate a stored run analysis without measurement |

`--plan` previews child commands and their environment. A coverage preview shows
where the verifier will pass the fresh run directory at execution. `--log-level
full|warn|error` controls output. You can put either option among the command's
selectors. `--results-dir PATH` puts verifier logs in `PATH/verify/`, SingleStep
reports and history in `PATH/singlestep/`, Mixed Load FPS reports in
`PATH/mixed-load-fps/`, legacy floppy FPS reports in `PATH/floppy-fps/`,
explicit FPS selections in `PATH/fps/`, component measurements and checks in
fresh directories under `PATH/component-performance/`, and public probe reports and build logs
under `PATH`. The verifier resolves relative paths
from the repository root. Give each experiment a new directory to keep its
SingleStep history separate. Ordinary crate coverage and CPU performance
benchmarks keep their own output paths.
`--exact` is accepted only with `test rust crate NAME suite NAME case NAME` or
`test runner singlestep case NAME`; it does not change the selected build profile
or vector comparisons. The focused Rust command fails if the named suite runs
zero or multiple tests. In SingleStep, `case` names one instruction group and
`sample` controls how many vectors from that group run.
CPU benchmarks use the Cargo benchmark target described below.
The aggregate SingleStep test saves suite results and combines the reports once
all selected groups finish. This reporting step runs even when a group fails.
Only `runner gui -- OPTIONS` forwards native switches to a separate program.
Counts must be positive. The parser exits with code 2 before execution if it sees
unknown or repeated selectors or missing or invalid values.
The `test_runner` crate contains test and benchmark targets with shared helpers
in `tests/common/`; chipset baseline recording has no executable entry point.
Benchmark analysis prints full output by default. Other commands print warnings
and errors by default. The verifier saves full logs in `.agent/tmp/verify/` by
default and keeps coverage command logs in the coverage run directory. Use
`--results-dir` to select another directory for command logs.

Examples:

```powershell
python tools/verify/verify.py test rust crate test_runner suite test_singlestep case test_sub
python tools/verify/verify.py test runner singlestep case test_move_w sample 500
python tools/verify/verify.py test runner singlestep case test_add_b --exact sample 5 --results-dir .agent/tmp/experiments/add
python tools/verify/verify.py test python directory tools/bootstrap/tests file test_bootstrap_contract.py case test_all
python tools/verify/verify.py check architecture case test_file_size_limits
python tools/verify/verify.py runner bench inventory --plan
```

The generic Rust path preserves the selected Cargo test's normal environment.
Selecting `test_singlestep` as the target uses the launcher with the unoptimized
`test` profile. Dedicated SingleStep commands and milestone execution use
`verification`: release optimization with debug symbols, debug assertions and
overflow checks enabled. The launcher checks the CPU library and selected Cargo artifact's
settings and rejects configuration overrides that disable these checks.
Ordinary crate tests and coverage retain their existing profiles.
In the dedicated SingleStep command, use `full` or `sample N` to choose how
many vectors to run.
Skill-owned scripts remain owned by their skills. Bootstrap, conversion,
indexing, worktree management, diary appending, tool installation and baseline
recording remain workflow operations with their own entry points.

For an assigned focused check, confirm that the tools and fixtures are available,
then run the exact documented command directly. The command needs no separate
execution skill. Keep the selected candidate stable and give concurrent
invocations separate writable build and report locations. Wait for the exit
status and inspect the reports from that invocation. Identify any failed,
interrupted, missing or unrun work. Authorization covers the selected check.
Get separate authorization for repairs, broader tests or coverage.
Use the [CPU diagnostic guidance](../../.agents/references/cpu-diagnostics.md)
when investigating an isolated instruction mismatch. Run the full standalone
SingleStep suite only when the user requests it.

## FPS verifier code

The [FPS package](fps/) handles case selection, host launch, compatibility
checks and reports. The [FPS benchmark directory](../../tests/fps/) contains
the workloads and compiled runners.

Each suite keeps case validation and reference comparison in `suite.py`.
Its `native/` and `browser/` modules launch Game in `window.py` or the engine
in `windowless.py`. The Python tests use the same structure where an assertion
applies to a specific platform and mode.

| Module | Verifier tests |
| --- | --- |
| [Selection and reports](fps/selection.py) | [Case selection and report aggregation](tests/fps_contracts/test_selection_and_reports.py) |
| [Shared execution](fps/execution.py) | [Release builds and process launch](tests/fps_contracts/test_execution.py) |
| [Floppy](fps/floppy_fps/) | [Floppy suite and launch tests](tests/fps_contracts/floppy_fps/) |
| [Mixed Load FPS](fps/mixed_load_fps/) | [Mixed Load FPS suite and launch tests](tests/fps_contracts/mixed_load_fps/) |

MX-FPS-01 uses the [native engine launcher](fps/mixed_load_fps/native/windowless.py)
in a separate verifier process. For a manual run with custom benchmark
arguments, use the [Cargo example](../../tests/fps/mixed_load_fps/README.md#measure-or-inspect-activity).

## Unused Rust dependencies and public functions

```powershell
python tools/verify/verify.py check unused dependencies
python tools/verify/verify.py check unused dependencies crate cpu
python tools/verify/verify.py check unused public crate cpu
```

The dependency commands run Cargo's compilation check for the selected
packages. They execute zero test suites and return a failing result when
Cargo reports an unused dependency in a selected package. Each finding names
the dependency and gives its manifest path and line. Both forms of `commit` and
the focused coverage commands read Cargo's build diagnostics for the selected
packages from their existing Nextest invocation, including on a warm build.
The verifier records the test results and whether the dependency check passed.
Cargo determines which dependency tables and targets this check covers. See
[Cargo's unused dependency lint](https://doc.rust-lang.org/stable/cargo/reference/lints.html#unused_dependencies).

Install the public probe's Python dependencies with
`python -m pip install -r tools/verify/requirements.txt`. The probe runs
Cargo with `--offline`. Before running the probe, populate the Cargo cache for
the checkout's lockfile, for example with `cargo fetch --locked` from the same
checkout. If a missing dependency blocks the pristine build, the report records
the failed baseline and the comparison is unavailable for that feature selection.

The probe copies the current working inputs to a disposable workspace. For each
selected feature configuration it first runs Cargo on the copied sources with
their original visibility. It then narrows the selected public functions to
crate-only visibility in that copy and checks them together. A simple public
re-export in the selected package keeps the function public. The builds make
`dead_code` a warning so Cargo can reach workspace consumers, including
integration test targets.
Narrowing an associated function can make Rust resolve its call to another
function and report a type error. If the call points to a single narrowed
function, the probe can restore that function's visibility and rerun the
check with the other edits in place.

A new warning identifies a candidate in the edited source. A precise reference
reported in any build excludes that function from the candidate list. Silence
is inconclusive. The `unused-public-*/report.json` file under `.agent/tmp/verify/`
records the functions, compiler diagnostics, build logs and consumers Cargo
reached. A retry confirms use when the call error disappears and Cargo
produces compiler output for every affected target. The report keeps both
build logs and identifies any unresolved errors. It also records omitted
configurations and source discovery gaps.
Inspect callers, re-exports, conditional code and external API obligations before
proposing a removal. Several functions narrowed together may become unreachable
as a group.

## English vocabulary

`check english` scans tracked files and new files Git does not ignore, using
the file types and path exclusions in [`check_english.json`](check/check_english.json).
`check english files PATH...` limits a diagnostic scan to the specified files.
A workflow English scan always checks the full working tree within the configured
scope. Both modes skip `.agent/tasks/` and the two Report Word Usage word lists.
Each completed scan prints an `[INFO] English scan report` line naming its UTF-8
JSON report under `.agent/tmp/english/`. The path
identifies this invocation and also appears in its command log. Use that path
when reading results from concurrent runs.

| Standalone exit code | Meaning |
| --- | --- |
| 0 | The scan passed. The report may still contain removal candidates. |
| 1 | The scan found unknown words or rejected a proposed batch. |
| 2 | A scan or verification error prevented a reliable result. An absent or invalid report also yields this status. |

`check all` runs the full English scan and records its pass or failure.
A request to run `check all` includes the English operation in the main
session. Under the
[workflow English rules](../../.agents/references/workflow-contract.md#workflow-english-checks),
the session uses that invocation's scan report even on exit zero.

The report gives the scan `scope`, `requested_files`, `target_count`, `scanned_count`,
`complete` and `exit_code`. Read all entries in `findings` together.

- `unknown_word` gives the source path, line, word and preview.
- `unused_entry_candidate` identifies an entry that might be safe to remove and
  explains why. Only a complete repository scan can show that a word is absent
  throughout the scan's scope. A file scan can assess spelling exceptions for
  the files it reads.
- `scan_error` identifies the failed phase, affected path when known and
  diagnostic. The report retains observations from inputs already processed.

When the scanner cannot assess a file's spelling exceptions for removal, it lists
the file and the reason under `deferred_owners`. The `inputs` field records the
scan's input paths and their checksums. It also lists the Git commits that
confirm the removal of files with their own spelling exceptions.

`check english removals PATH` reads a JSON array of the exact `entry` objects
from current removal candidates. A `word_list` entry identifies its list path
and one-based line. A `file_word` entry identifies the configuration path, the
file the exception applies to and the zero-based array position. Both include
the stored spelling and normalized term. The check simulates removing all proposed declarations
together, including changes to the scanned list text. It compares unknown words
at their source occurrences. The report includes the checked entries, the
differences, any deferred entries and `validation.accepted`. The checker accepts
the batch only if the scan completes, every entry can be assessed, and no unknown
word occurrence is added or hidden.
An accepted batch can return 1 if it preserves unresolved unknowns.

The checker and validator leave source files unchanged. Reports capture one
invocation's inputs and remain disposable. During
[Correct English](../../.agents/skills/TA-WF-Step-correct-english/SKILL.md), the
main session follows the
[procedure to validate and apply removals](../../.agents/skills/TA-WF-Step-optimize-english-vocabulary/SKILL.md#validate-and-apply-removals).

## Browser build verification

For standalone implementation and master repairs that change GUI code,
workspace manifests or the browser build pipeline, include
`python tools/verify/verify.py check web`. During
[Implement Task](../../.agents/skills/TA-WF-Main-implement-task/SKILL.md),
the runner uses a distribution built on the current inputs for a selected
browser interaction test. If it needs to build that distribution, the runner
runs `python tools/web.py build` as part of the test assignment.
Implement Task defers standalone gates to final verification when selected.

Every `commit` profile selects the same `WebAssembly build` gate after
preflight and before coverage. The gate runs `tools/web.py build` with the
verifier's Python interpreter. The launcher processes assets through Trunk
using the production shared memory flags.
The launcher sets `CARGO_BUILD_WARNINGS=deny`, so Cargo lint warnings such as
unused workspace dependencies fail both ordinary web builds and the gate.
This does not change the centrally reviewed Clippy permissions. Non-lint Cargo
warnings are outside this Cargo setting's scope.

The browser build requires Python, Trunk and nightly Rust with `rust-src` and
the `wasm32-unknown-unknown` target. Follow the
[browser build setup](../../.agents/references/developer-setup.md#webassembly-browser-canvas-trunk)
and put Trunk on the executable search path. The verifier runs the selected
build and check commands in the current environment and reports failure if a
tool is missing or the build fails.

## Case reports

Run tests and benchmarks directly from the intended checkout. Set both
`AMIGA_TEST_TASK_ID` and `AMIGA_TEST_EXECUTION_ID` to save a case report for an
assigned task. Unassigned runs discard case reporting and return their usual
test or benchmark results. See the [capture guide](../telemetry/README.md#case-reports).

When case reporting is enabled, the launcher prints the path to its Markdown report.
Open it to find the case attempts and durations for that invocation, with links
to the native event journal, command output and child reports. The existing
reports still provide command wall times and coverage.

The primary checkout retains these files when a linked worktree is removed.
See the [archive layout](../telemetry/README.md#case-reports) for
invocation metadata and interrupted-run recovery.

| Entry point | Details recorded for each case |
| --- | --- |
| `verify.py test rust`, `test runner standard` | Cargo test binary and case or doctest identity, outcome and native failure output. Stable libtest leaves per-case elapsed time unavailable. |
| `verify.py test coverage`, commit coverage and direct nextest | Native nextest starts, outcomes and each reported attempt's elapsed seconds. |
| `verify.py test python`, `runner unittest`, `runner python` | Unittest cases, native outcomes and monotonic timing. The parallel runner also captures subtest intervals and worker output. Standard discovery retains suite fixtures. |
| Book Review `run_tests.py` | Dependency setup, native unittest results and the suite's shared browser lifecycle. |
| `verify.py check architecture` | Named cases in the protected checker's existing unittest suite. Build and static scans without named cases report command status. |
| SingleStep and milestone | Original vectors, host seconds, expected guest clocks and comparator failure diagnostics. |
| `verify.py runner bench`, CPU `measure` and `verify.py test fps MX-FPS-01 engine` | Original outer attempt seconds and native series. For a CPU retry, the archive retains the reason, the results from both attempts and any host load readings. |

The first command selects a timed Rust case. The second discovers Python tests
by filename.

```powershell
python tools/verify/verify.py runner rust -- cargo nextest run -p config --test test_config -E 'test(=test_default_config)' --no-tests fail
python tools/verify/verify.py runner unittest -- discover -s tools/artifacts/tests -p test_report.py -q
```

The Rust launcher also accepts `cargo test` with native binary, profile,
ignored-test and output options. Use that route for Cargo doctests and its
scheduling behavior. The launcher uses libtest's named `pretty` format on the
console and in the attached native log when no format is set or when the caller
requests `--format terse`, `--format=terse`, or a libtest quiet flag. The same
Cargo run supplies the case names and outcomes for the report. If the native
output lacks individual results, the report retains any available suite counts
and marks individual case reporting incomplete. Explicit libtest JSON or JUnit
output passes through to the native log, and individual case reporting remains
incomplete. When Cargo exits with a named case still running, the report records
an aborted attempt
with unavailable case duration and keeps Cargo's exit status. Nextest
provides native elapsed time for the final attempt. Earlier retry timings use
the precision of nextest's status lines when available, and diagnostics remain in
the native output. The report marks missing retry timings as incomplete.
For explicit Python IDs, pass the usual `unittest` module, class or method name
after `verify.py runner unittest --`. Plain external Cargo and Python commands bypass these
repository launchers.

## Saved SingleStep reports

SingleStep runs place reports in `.agent/tmp/singlestep/` by default. With
`--results-dir PATH`, the verifier uses `PATH/singlestep/`. Inspect the output of
the actual run to establish the current verdict. Milestone verification requires
a new execution.

The single `#[test]` entry point calls `common::singlestep_suite::run_suite()`
to run the selected instruction groups on a limited number of worker threads.
The suite catches group assertion failures so each selected group can finish.
Each suite writer saves its own result and rotates its own history. Before the
final assertion, the same Rust process calls `common::reporting::update_global_summary()`
once to update `summary.json`, `summary.md` and `diff.md` in the selected results
directory. The summary lists totals, a table of all saved suites and the names
of all failing cases. The diff lists cases that moved from pass to fail or from
fail to pass, along with suites that have no previous result. Both reports order
the suites and cases for comparison.

Open the generated Markdown files directly after a SingleStep run. The reports
show the current run's status, report count and vector count separately. Saved
totals can span multiple runs because each suite retains its latest and previous
result. The launcher marks the run incomplete if the Rust test results or their
report metadata are missing, the selected groups did not finish or no groups
matched. If the test fails and report finalization also fails, the launcher
keeps the test failure status. If the test passes but reporting fails, the
launcher still returns a failure.

Full CMP and filtered CMPM have distinct report identities, for example
`Real68k::CMP.b` and `Real68k::CMP.b::CMPM`. Diffs require matching selection
identities and sample limits. Reports missing required fields such as `selection`
fail to load; parsed reports with an explicit empty selection are excluded from
comparisons. New and removed case names remain excluded from status-change comparisons.

Direct Cargo execution of `test_singlestep` also finalizes reports automatically.
The standard libtest runner sees one aggregate test. The existing verify `case`
selector matches group names inside Rust through `SINGLESTEP_CASE`; sample limits
still control vector counts only. For direct Cargo execution, select a group with
the same environment variable. Set `SINGLESTEP_EXACT=1` when the group name must
match exactly:

```powershell
python tools/verify/verify.py test runner singlestep case test_add_b profile verification sample 50
```

Set `SINGLESTEP_FULL=1` for all vectors; direct Cargo otherwise retains the
per-group sample defaults. `RUST_TEST_THREADS` controls group worker count,
defaulting to available logical CPUs. `SINGLESTEP_RESULTS_DIR` selects an isolated
report/history directory. Launchers reject concurrent use of the same directory
through `run.lock`; direct Cargo runs must also be kept separate. A killed or
aborted process cannot finish Rust aggregation; its metadata is incomplete and
older summaries only describe earlier runs.
After forcibly terminating a launcher, inspect its process and `run.json` before
removing an abandoned lock. Build failure does not aggregate stale reports.
Complete test diagnostics are retained in `execution.log`; `--log-level full`
prints them after execution. `timing.json` separates already-built execution and
finalization; the launcher prints build/reuse time separately.

## Component performance benchmarks

See the [component benchmark catalog](component_performance.md) for
each case's workload, timing unit and output checks.

The benchmark tool builds the native targets and runs one case at a time.
The cases cover the CPU, Blitter, Copper, Agnus, Denise, the frame builder,
Paula, CIAs, memory and input connectors. Each case checks the work produced
by the timed batches. The CPU case uses the pinned assembler described below
and measures one complete compression and decompression round trip, including
the program's memory accesses and control flow. Each case declares its own
completed work unit. The raw report identifies the case, its fixture and its
verified work.

```powershell
python tools/verify/verify.py runner bench components inventory
python tools/verify/verify.py runner bench components all
python tools/verify/verify.py runner bench components component agnus
python tools/verify/verify.py runner bench components case CIA-01-cascade duration-ms 100 series 3
```

The defaults are three series of at least 100 ms each. The inventory lists the
`cpu`, `agnus`, `denise` and `machine_loop` groups and their case IDs. Each
measurement keeps a fresh results directory. Stop competing builds and
benchmarks before measuring. The tool records the compiler version, the
repository Cargo configuration digest, whether local build overrides are present,
the Cargo profile and the executable digest.

Each directory contains the benchmark reports and `attempts.json`. The latter
records the work and timing settings, samples, build provenance and total time
spent building and measuring. An incorrect result or unavailable measurement
appears against the affected case.

```powershell
python tools/verify/verify.py runner bench components compare reference proposed-reference.json attempts attempts.json
```

The comparator reports signed changes in host time per unit of emulated work.
It checks each case's fixture, work counts, protocol and recorded build settings
before comparing times. For confirmation, keep each session directory and add
its attempt to the case's array in a separate comparison input in run order.
Use a proposed reference during calibration.

Run the component check separately when diagnosing a performance result. The
default command uses the CPU case and the same approved reference as `verify commit`.
To evaluate another reference, select it with `reference FILE`. Repeat
`case ID` for each case to check, or omit all case selectors to check every
case in that reference.

```powershell
python tools/verify/verify.py runner bench components check
```

The CPU gate measures host time per verified compression and decompression
round trip. It starts with three one-second series, adds up to three more series
if the measurements are disturbed, and independently confirms a stable change
outside the approved ±10% band. Confirmed slowdowns and speedups both fail.
Missing or incompatible inputs, incorrect guest work and unresolved measurements
also prevent a pass. The summary (`gate.json`) and every raw run remain under
the printed results directory. By default the gate creates a fresh directory
under `.agent/tmp/component-performance/`. The Verify option `--results-dir
PATH` gives the measurement and check a reusable results parent.

## CPU benchmark entry point

The active CPU measurement catalog is [benchmarks/m68k](../../benchmarks/m68k/README.md).
The command `./tools/bootstrap/bootstrap.ps1 -Assembler`
installs the pinned x86-64 assembler at a fixed path for the host.

| Host | Executable path |
| --- | --- |
| Windows | `tools/m68k-asm/x86_64-pc-windows-msvc/m68k-asm.exe` |
| Linux | `tools/m68k-asm/x86_64-unknown-linux-gnu/m68k-asm` |
| macOS | `tools/m68k-asm/x86_64-apple-darwin/m68k-asm` |

The runner checks the installed executable's SHA-256 against the manifest
before reading its version and records both values in the benchmark report.

Install the monitor dependency with `python -m pip install -r tools/verify/requirements.txt`.
`runner bench inventory` writes `decoder_inventory.csv` and
`structural_groups.csv` under `benchmarks/inventory/`. The first lists the
decoder's classification for each primary opcode. The second groups legal
opcodes by the shared execution steps the decoder selects. The command prints
the counts of legal encodings, decode exceptions and groups. Use these files
to find candidate benchmark inputs. Measured cases and their results come
from running the benchmarks.

```powershell
python tools/verify/verify.py runner bench
python tools/verify/verify.py runner bench case add/add_w_d1_d0 duration-ms 50 series 1
python tools/verify/verify.py runner bench cases .agent/tmp/benchmark_cases.txt
python tools/verify/verify.py runner bench mnemonic ADD
python tools/verify/verify.py runner bench opcode D041
python tools/verify/verify.py runner bench inventory
python tools/verify/verify.py runner analyze benchmarks/results/<run-id>
```

Each measurement invocation creates one `benchmarks/results/<run-id>/` directory.
The manifest records the selected cases, effective duration and series count,
all attempts, host-load observations, failures and the run status.
The Rust runner executes complete guest programs and resets CPU and memory
outside each timer.
The default is three series of at least 400 ms of timed execution per case.
The runner selects the lowest nanoseconds per target among the series as the
whole-workload cost. For an assigned task, the case report retains all series.
The runner executes the guest only as part of the measured workload, without a
separate inspection run.
Assembly sources and binaries stay under `.agent/tmp/benchmarks/cpu_performance_tests/`.

During each measured series, the external monitor samples the pinned host core.
It samples all logical cores when affinity is unavailable. The Python benchmark
launcher uses those samples to subtract the benchmark process's CPU time from
host busy time. It treats more than 20% average external busy time in any series
or an unavailable observation as a load disturbance. One disturbed attempt triggers
one full-case rerun with the same settings. The manifest keeps both attempts, and
a second disturbance marks the result. If execution fails, the launcher records
a failed case and skips the retry.

Once the launcher records the run as `complete`, it automatically writes
`aggregate.json`, `aggregate.csv`, `anomalies.json`, `comparison.json`,
`baseline_comparison.json`, `cross_case_anomalies.json`, `a7_comparison.json`
and a readable `report.md`.
Explicit analysis reads stored data and regenerates those reports without a new
measurement. Analysis and comparison require a complete run. For the comparison
with a previous run, the tool selects for each case the latest earlier completed
full run available locally with matching settings and evidence of equivalent
host conditions. Each case must also match the source, configuration, image,
target count and CPU clocks.

The baseline comparison uses the approved
`benchmarks/m68k_benchmark_baseline.json` and `.csv` directly, so it also works
when older local run directories are unavailable. It reports new, missing,
disturbed and incompatible cases separately from comparable timing changes.
Both comparisons require evidence of equivalent host conditions before reporting
timing percentages. New runs leave host equivalence unverified, so their reports
give no timing percentages for either comparison.

Within a run, the cross-case report compares matched ADD/SUB, ADDI/SUBI,
ADDQ/SUBQ, ADDA/SUBA, AND/OR, ANDI/ORI/EORI and NEG/NOT workloads. Matches
require the same target count, CPU clocks and normalized program shape. For canonical
addressing forms, operand size and source/destination direction are separated;
the gap at each mode is compared with the median gap across matched modes.
Other matched variants receive direct comparisons. The A7 report compares the
same instruction on A7 with matching A0-A6 workloads after normalizing register
numbers in the program. Unmatched cases remain visible in machine-readable data.
The Markdown report lists timing deviations of at least 5% when they also
exceed their measured series spread. For a case, the spread is the largest
minus the smallest measured series time per target, divided by the median
time per target and expressed as a percentage. The report also lists baseline
regressions when comparable timings exist, baseline comparison limits,
incompatible cases, failed or load-disturbed measurements and series spreads
of at least 10%. It collapses the series-spread rows for quick review. These
thresholds flag measurements for diagnosis. They supply no pass/fail verdict or
estimate of statistical confidence. Since the whole-program times include helpers,
they cannot establish isolated opcode latency or CPU correctness.

The launcher automatically replaces the trackable
`benchmarks/m68k_benchmark_current.json` and `.csv` files only after a successful,
complete catalog run with default parameters. It also
writes `m68k_benchmark_anomalies.json`, `m68k_benchmark_baseline_comparison.json`,
`m68k_benchmark_cross_case_anomalies.json`, `m68k_benchmark_a7_comparison.json`
and `m68k_benchmark_anomaly_report.md`
beside them in `benchmarks/`. When committing the current snapshot, include these
reports for review. The run directory retains its own detailed copies.
Filtered runs and shortened development runs receive reports only in their run
directories. `runner refresh RUN_DIRECTORY` can replace matching cases in
the current snapshot from one completed, undisturbed filtered run with the
same settings, workload fingerprint, target count and CPU clocks. The command
requires evidence of equivalent host conditions and rejects a refresh when
that equivalence is unverified, as it is for new runs. The current CSV
and JSON remain paired by SHA-256. The JSON's `case_sources` records each
replaced case's run ID. A successful refresh regenerates the root anomaly reports
from the combined current snapshot. A `cases FILE` selector reads one case ID
per line, so related instruction and addressing-mode workloads can be measured
together. Reanalyzing an older full run cannot replace newer root files.

### Promote the approved CPU benchmark baseline

The approved baseline remains tracked in Git. The runner never updates it.
The user reviews the current snapshot and its reports and explicitly approves
the complete JSON/CSV pair before promotion. The pair may include documented
filtered-run refreshes. Follow
[Reference Artifact Integrity](../../.agents/references/protected-verification.md#reference-artifact-integrity).

Before copying the pair, establish how to regenerate the root reports against
the new baseline. If the current snapshot comes from a single qualifying full
run and its measurements are still available, run
`python tools/verify/verify.py runner analyze RUN_DIRECTORY` with that run
after copying. Successful analysis regenerates the run-directory reports.
It also rewrites the current pair and root reports when the run meets the
default full-catalog conditions and its run ID is at least as recent as every
source in the current snapshot.

The CLI has no command to rebuild only the root reports for a saved composite
snapshot. Analyzing its older base run writes that run's reports and skips
root publication. `runner refresh` requires a strictly newer run for each
replaced case, so replaying a refresh already recorded in the snapshot fails
and an accepted refresh changes the current pair. To promote a saved composite,
wait until the user approves a way to regenerate and verify the
reports for the exact approved pair or selects a different pair for review.

The commands below copy the approved pair and show the baseline diff. Use them
after review and approval and once a way to regenerate the reports is available.

```powershell
Copy-Item -LiteralPath benchmarks/m68k_benchmark_current.json -Destination benchmarks/m68k_benchmark_baseline.json
Copy-Item -LiteralPath benchmarks/m68k_benchmark_current.csv -Destination benchmarks/m68k_benchmark_baseline.csv
git diff -- benchmarks/m68k_benchmark_baseline.json benchmarks/m68k_benchmark_baseline.csv
```

After the copy, regenerate the root anomaly reports, including the baseline
comparison. Check the baseline and current run IDs and the per-case timings
in `m68k_benchmark_baseline_comparison.json` against the two JSON snapshots.
For a composite, check that the Markdown report lists the refresh sources
recorded in `case_sources`. Review the baseline and report diffs together,
then follow the normal commit verification and commit policy.

<a id="completion-verification"></a>

## Commit and milestone verification

Run selected profiles directly from the intended checkout:

```text
python tools/verify/verify.py commit
python tools/verify/verify.py commit --no-coverage
python tools/verify/verify.py milestone
```

The commit and milestone profiles use the same commands on clean checkouts and
checkouts with staged, unstaged or new files. Before local integration, run
`python tools/verify/verify.py commit --plan` to inspect the commit profile's
selected commands and environment. The preview runs no checks, prepares no
media and writes no reports. The commit profile runs these phases in order.

1. Check Obsidian frontmatter, formatting, architecture, hardware quality and
   code quality.
2. Check the Clippy invariants and build the production WebAssembly application.
3. Run the ordinary workspace Rust tests once with Nextest, including integration
   tests and excluding `test_runner`. Bare `commit` instruments the build and
   writes the [coverage reports](#coverage-guided-testing) for this run.
   `commit --no-coverage` runs the same tests in the ordinary build and skips all
   coverage steps. This option applies only to `commit`. Verify Master uses it
   when the full profile is due. Both forms fail if Nextest selects no tests.
4. Run every `test_*.rs` integration target in `crates/test_runner/tests/`
   except `test_singlestep`. This includes the benchmark workload, SingleStep
   mutation, SingleStep override and transaction checks. A harness with no
   standard targets fails commit selection. Then run Artifact report contracts,
   Verification CLI contracts and Workflow capture contracts, once each in
   that order.
5. Run the two uncapped Mixed Load FPS engine cases serially in release mode.
   MX-FPS-01 runs the native machine loop. MX-FPS-03 runs the browser worker in
   headless Chromium. Compare each result with its approved reference.
6. Run floppy FPS tests FL-FPS-01, FL-FPS-05, FL-FPS-09, FL-FPS-11 and FL-FPS-13 one at a time. Each test
   starts with a fresh copy of its disk image and runs without a window, as
   fast as the host can emulate the Amiga. In FL-FPS-01 and FL-FPS-05, the
   verifier checks the read or write count at the start of the four-second
   measurement, after about two seconds and at the end. Each reading after the
   first must be higher than the previous one. In FL-FPS-09, FL-FPS-11 and FL-FPS-13,
   the verifier checks the expected DF0 state at the start and end of the
   measurement.
   Each test's measured FPS must be within 5% of its saved reference. See the
   [FPS guide](../../tests/fps/README.md).
7. Check `cpu/rle_roundtrip` against the
   [approved reference](../../benchmarks/component_performance_reference.json).
   Both commit forms require this case even when no related files changed.
   See [Component performance benchmarks](#component-performance-benchmarks).

The ordinary workspace tests include a desktop GUI case that checks Kickstart
recognition, the displayed labels and the bytes loaded at startup. Supply an
authorized Kickstart 1.3 ROM at `tests/kickstarts/kickstart-1.3.rom` in the
checkout before running `commit`. A missing or unreadable ROM fails the test.
The test checks the image size and SHA-256 against the tracked
[Kickstart manifest](../../tests/kickstarts/manifest.json).

The [quality command list](commands.py) identifies the scripts behind each gate.
The Clippy gate reads [its permissions file](check/clippy_permissions.json).
For the configuration and inputs of a selected check, use its command in
`commit --plan` and the log from the actual invocation.

The engine cases use the embedded Mixed Load FPS program and run without a
Kickstart ROM. The verifier compares release toolchain and browser runtime
settings. See the
[Mixed Load FPS requirements and browser selection](../../tests/fps/README.md#prepare-the-host)
before running `test fps mixed_load_fps engine` to measure just those cases. The verifier
shows each selected verdict and the report path. Every selected comparison
must pass in the current invocation.

The milestone profile first scans for candidate unused public functions in every
Cargo workspace package. It starts full SingleStepTests only after every probe
succeeds and produces a fresh, valid report with an empty candidate list. The
scan uses all workspace members, even on a clean tree or when the changes affect
only a few packages. A package can pass when the probe finds no public
functions to narrow. The probe still recognizes expected compiler errors from
its temporary visibility edits.
The commit profile omits this scan.

Verify prints each candidate's package, function, source location and report.
Check callers and re-exports and remove confirmed unused code. For a failed or
incomplete probe, consult the reported reason and any available build log. Each
sweep keeps its package reports in a new `unused-public-workspace-*` directory
under `.agent/tmp/verify/` or the selected `--results-dir <path>`. Rerun the
milestone profile after addressing the findings.

After full SingleStepTests, the milestone runs Bootstrap contracts, Graphify
contracts, Conversion contracts, HTML conversion contracts, PDF conversion
contracts, Book review contracts and RAG MCP contracts once each in that order.
A missing suite directory fails selection for its owning profile before any
child commands start. A Python suite failure appears in the report and fails
its profile. Verify continues with the later independent commands. Both explicit
selection and changed-input diagnostics can select from all ten registered suites.

On Windows, after the Python suites, the milestone runs APP-01 Workbench,
APP-02 X-Copy DOSCOPY with Verify, and EXT-06 Vigilante in that order. It selects
one exact release test per case. Each case checks its fixtures before launching
the guest. Workbench and X-Copy boot from managed Library copies and check
the mounted outputs and original inputs separately. Vigilante compares its
captures with the approved native baseline.
The reference capture command remains available for diagnosis. A missing or
invalid fixture fails its case before guest launch. If a case fails, Verify
still runs the remaining cases. The milestone fails if a required case fails
or runs zero tests. On other hosts Verify reports the cases as Windows-only.
Routine commit and fast test selections omit these cases.

The milestone builds the production WebAssembly application and a separate
Chromium verification build from the current checkout. The verification build
can read state from the worker that owns the machine. Each build has its own
output directory. After both builds succeed, Verify runs two required
headless Chromium integration suites.

- The disk write-back suite holds open a real Chromium file stream and checks
  that Pause stops advancing the machine while the stream closes. It checks
  that Quick load restores drive assignments and uses current disk bytes, and
  that the guest can read selected ZIP and 7z disks. It also runs the native
  test that requests Studio while the owner awaits acknowledgement for a real
  ADF write.
- The worker runtime suite checks startup, presentation, input and failure
  handling. At both toolbar widths it exercises the production Player's
  Quick save and Quick load controls and checks that the former state-file
  shortcuts open no application dialog or download. To also exercise a Rust
  worker trap, run `python crates/gui/tests/browser_worker_runtime.py --rust-failure`
  after building both distributions. The trap uses the verification build.

A build failure skips the suites even when an older distribution exists.
A failed suite fails the milestone.

The browser suites use the Playwright Python package. Set
`AMIGA_FPS_BROWSER_EXECUTABLE` to select a browser executable. Otherwise the
suites select Playwright Chromium or fall back to Google Chrome.

The final phase runs and compares MX-FPS-02 in desktop Game and MX-FPS-04 in browser
Game at 4×. Each desktop sample boots its own managed DF0 disk from a
temporary Library. The approved MX-FPS-02 reference applies to the predecessor's
Manual boot, so a valid Library measurement is `unverified`. These cases
require the verified local Kickstart 1.3 ROM and
foreground access with a compatible graphics backend and display scale through
warmup and timing. The runner checks viewport stability throughout warmup and
timing. The report flags a detected local compiler or release build override.
An otherwise valid comparison with that flag is `unverified`. For browser
cases it records the fixed software target `wasm32-unknown-unknown`. Check the
[Kickstart manifest](../../tests/kickstarts/manifest.json) for the ROM and the
[Game measurement requirements](../../tests/fps/README.md#prepare-the-host)
for the run conditions. Use `test fps mixed_load_fps game` to measure the two
Game cases, or `test fps mixed_load_fps all` to measure all four cases.

The profile then runs FL-FPS-02 and FL-FPS-06 at 4× in separate fullscreen
Game sessions with separate managed Library disks. Keep the Game window in
the foreground from startup until the FPS measurement ends. The write test
reopens the managed disk and verifies the scratch sector, the rest of the
disk and the untouched original. Each valid measurement needs a compatible
reference and must be within 5% of it. The current references describe Manual
boot. See the [FPS guide](../../tests/fps/README.md)
for case and platform selection. The two profiles continue to select the
native floppy cases. Select browser floppy cases manually during calibration.

`milestone` and `milestone singlestep` run the same profile. The
[Windows floppy application guide](../../tests/apps/README.md) lists the
desktop prerequisites and commands to rerun individual cases.

The caller chooses the checkout and isolates shared build outputs between
competing invocations. Each invocation executes its selected checks and reports
the commands it ran, failures and work it did not run. The profiles provide no frozen trees,
saved verdicts, reuse of passing groups, entry-point batch locks, sealed commits
or Git publication commands. Review, commit, merge, language audit and removal
of local task files and worktrees each follow their own procedures.

### Generated timing report

Each ordinary verifier invocation writes a separate `test-runtime-report.md`
under `.agent/tmp/verification/diagnostics/`. The console prints the report's path
and content digest for archive lookup. `--results-dir` controls where the
verifier writes command logs and public probe, SingleStep, Mixed Load FPS and floppy FPS outputs.
Each invocation still needs its own verdict.

The report records elapsed wall time for each child command, including output
handling and result validation, and lists failures and unrun work. A Cargo
command's row includes build and execution. For a runner's narrower
measurement, use its own report, such as the timing that excludes CPU and memory
reset in the CPU benchmark. The instrumented test run, coverage export and
summary have separate rows. Use the command verdict to establish whether a
gate passed.
Failed report writing is reported as an incomplete invocation.

Native case reports and logs normally already survive in the primary checkout.
Preserve local timing reports, coverage and other ignored outputs with the
[artifact tool](../artifacts/README.md) before removing a task worktree.

### Bounded parallel execution

The verifier runs Bootstrap, Graphify, Conversion, HTML, PDF, RAG, Artifact,
Verification CLI and Workflow capture tests through `run_tests.py`. Each unittest
method runs in its own process with a private working directory and temporary
directory. The runner limits concurrent workers within the group and honors
explicit serial markers. The verifier finishes one group before starting the
next. Directory, file and case filters apply before workers start.

Book Review uses its dedicated runner and shared browser lifecycle. Explicitly
selected directories outside the registered groups use standard unittest
discovery. Rust test runners keep their native scheduling.

A failed preflight or build check lets the remaining commands in its phase run
and defers every later phase. A failed coverage step stops the remaining coverage
commands and lets the independent groups run. A failed ordinary workspace test
in `commit --no-coverage`, a failed harness or a failed Python group also leaves
a failed verdict and lets the later groups run. The timing report records
commands deferred by a failure as missing.

### Coverage-guided testing

Use these commands for selected whole-package or workspace tests with coverage.
You can run these measurements on their own when you only need coverage results.

```powershell
python tools/verify/verify.py test coverage crate denise
python tools/verify/verify.py test coverage workspace
```

Both commands use the commit coverage pipeline to run all ordinary tests of the
selected packages. Choose the package command to measure the named package only.
Packages that depend on it are outside that selection. Use the workspace command
for an explicitly requested broad audit. Neither command accepts a suite or case
filter that could present a partial run as complete package coverage.

Run the remaining processing steps separately when you already have complete
test inputs from a saved run.

```powershell
python tools/verify/verify.py test coverage export RUN_DIRECTORY
python tools/verify/verify.py test coverage report RUN_DIRECTORY
```

Export uses the recorded binary inventory, test scope and raw profiles.
Report reads the resulting export and uses the saved package or workspace
scope. Both steps create new files in the supplied directory. To reproduce an
existing report, preserve the original run and work in a separate directory
containing its inputs.

Coverage requires `cargo-nextest` 0.9.123 or later. The
[Nextest 0.9.123 release notes](https://github.com/nextest-rs/nextest/releases/tag/cargo-nextest-0.9.123)
describe the option that streams Cargo's build records while Nextest collects
the test binary inventory. The verifier saves the build records and the binary
and tool identities needed for export. It passes the complete inventory to
Nextest in memory.

Each measurement allocates a fresh `.agent/tmp/coverage/run-<timestamp>-<suffix>/`
directory. The verifier prints the exact path and passes it to each coverage
command. Open the three reports together after the verifier reports that the
set is complete.

- `summary.json` gives per-file and total line, function and region counts.
  Its `verification_scope` identifies the test packages, current source scope
  and Cargo target directory. It records an explicit compilation target when
  one was selected. A new default native build records `null` for that target.
  A report regenerated from an older scope can omit the target field.
- `coverage.json` contains scoped LLVM data, including function counts and
  source segments.
- `gaps.md` lists per-file missing counts, unexecuted function entry locations
  and zero-count source spans, including partial-line gaps. A span's end
  coordinate is exclusive. Function entries combine instantiations at the same
  source location. Zero-count regions in individual function instances can still
  execute in another instance. Inspect the test scenario and assertion before
  adding tests.

Cargo reuses the instrumented build cache under `.agent/tmp/coverage-target/`
and decides which inputs need rebuilding. Nextest runs its selected population
once. Each test process and its children write raw profiles to the run
directory. The verifier identifies the executable or library that produced each set of
counters and runs LLVM with the matching inputs. Each executable or library
uses its own profile. The final reports combine the exports by source location
and preserve execution counts and uncovered regions, including portions of
lines.

The run directory keeps the binary inventory needed for export, Cargo build
records, profile attribution, per-program raw and merged profiles, LLVM input
lists and exports, and the combined reports. For new runs, export uses the same
LLVM executables selected during the test run and checks their contents against
the saved digests. The verifier sends profile paths to LLVM in files so the
launch commands remain short for large workspaces.
It uses the Rust toolchain's `llvm-objdump` to match linked profile names to
the current raw profiles. The run fails when a profile cannot be assigned
unambiguously to its emitting object.

On Windows, if the run path contains non-ASCII characters or percent signs,
the test processes write counters to a fresh temporary directory with an ASCII
path and no percent signs. The verifier moves the counters into the run
directory before export. If the default temporary location is unsuitable,
set `TMP` or `TEMP` to an existing writable directory with an ASCII path and no
percent signs. The test log records the temporary path for counter recovery
after interruption or a failed transfer.

If a test, export or report write fails, the verifier identifies the step and
keeps its available inputs and logs. It reports a successful coverage run only
after writing all three reports. A failed coverage step still lets independent
commit groups run. After an interruption, wait for that invocation's processes
to stop before retrying. A retry allocates a fresh run directory and can reuse
the build cache. To archive just the selected run, use the
[artifact tool's `--include` option](../artifacts/README.md#preserve-task-outputs).

Reports include current instrumented files in the selected ordinary packages.
The recorded target and build determine which conditional code is measured.
LLVM's summary gives the region counts. The Markdown report identifies source
locations to inspect.

During [Implement Task](../../.agents/skills/TA-WF-Main-implement-task/SKILL.md),
the runner returns test outcomes and the paths for the measured run. The
implementer reads the exact run's reports alongside the requirements, changed
production code, affected callers and assertions. Check whether an omitted suite
already tests the behavior before declaring a test missing. Use the
[coverage criteria](../../.agents/references/testing-criteria.md#coverage-and-adequacy-assessment)
to identify meaningful tests or stronger assertions within the approved scope.
Report pre-existing unrelated gaps separately. During
[Verify Master](../../.agents/skills/TA-WF-Main-verify-master/SKILL.md), reviewers
assess assertions using the integrated changes, ordinary test results and gates.

Refresh the measurement after code or test changes when the selected
assessment needs results for the changed version. Attribute results to the
successful run and its source and index inputs. Execution coverage shows what
code ran. Assess the assertions through test review, the hardware scenarios
through complete runs, and performance through benchmarks.

### Selection from changed inputs

Without a directory selector, `test python` uses Python tool ownership in
`commands.py` to select suites affected by staged changes, unstaged changes,
new nonignored files and both paths of a rename. A clean checkout selects no
suites. If you name a directory, the verifier runs its suite even if that
directory has no changes.
Use `file PATTERN` and `case FILTER` to narrow the directory's tests.

Scoped documentation review and metadata/link, semantic, language and diary work
are selected separately. A successful profile does not assert that those operations
ran. A due English workflow uses `check english` for the full scan.
`check english files <paths>` remains available as a diagnostic.

## 1. M68000 SingleStepTests (Generated Reference Verification)

The tests compare the CPU core with **Tom Harte's `SingleStepTests-680x0`** suite.
They read vectors from the local `ref_src/SingleStepTests-680x0/68000/v1/` directory.
If the vectors are missing, follow the
[instructions to provision the vectors](#provisioning-vectors).
The suite contains 124 per-instruction test files and ~1,000,000 randomized vectors.
A software implementation generated the vectors. They provide no direct physical
68000 measurements. The [upstream methodology](https://github.com/SingleStepTests/680x0#methodology)
describes the checks applied to that software implementation.

### Execution Modes

#### A. Fast Smoke Test (Sampled)
For an explicit sample of up to 50 cases per ordinary instruction test:
```powershell
# Run sampled SingleStepTests across all implemented opcodes
python tools/verify/verify.py test runner singlestep sample 50

# Run tests for a specific instruction or family
python tools/verify/verify.py test rust crate test_runner suite test_singlestep case test_nop
python tools/verify/verify.py test rust crate test_runner suite test_singlestep case test_add_b
python tools/verify/verify.py test rust crate test_runner suite test_singlestep case test_move_w
```

#### B. Full Exhaustive Verification (`SINGLESTEP_FULL`)
Setting `SINGLESTEP_FULL=1` removes the ordinary per-suite sample limit. For each
vector it executes, the test compares CPU state, instruction clocks and the time,
direction, address, size and data of each transaction callback. Internal delays
remain part of the expected timeline. Every mode uses the same assertions. The
named tests select all 124 JSON files. Filtered CMPM tests also exercise subsets
of the CMP files. The test loads initial RAM into the isolated fixture and checks
writes through committed transaction callbacks. The reference's `final.ram`
adds no separate CPU assertion. See the callback interface's timing and
electrical signal limits in the
[CPU verification specification](../../Obsidian/Amiga/Design/Verification/CPU%20SingleStepTests.md#12-input-scope-and-complete-verification).

```powershell
python tools/verify/verify.py test runner singlestep full
```

#### C. Custom Sample Limit (`SINGLESTEP_LIMIT`)
To evaluate an arbitrary sample size (e.g. 200 or 500 test cases per opcode):
```powershell
python tools/verify/verify.py test runner singlestep sample 500
```

<a id="provisioning-vectors"></a>

#### D. Provision the SingleStep vectors

Run this command from the repository root to prepare the SingleStep vectors.

```powershell
./tools/bootstrap/bootstrap_sources.ps1 -SingleStep
```

The script downloads the SingleStep archive if fewer than 124 JSON files are
present in `ref_src/SingleStepTests-680x0/68000/v1/`. It extracts ZIP and gzip
archives and puts the JSON files in that directory. The summary reports `[OK]`
with the file count when at least 124 JSON files are present.

---

## 2. Ordinary CPU Wait-State Verification

The CPU crate suites use PhysicalMemory and a small AddressBus wrapper. The
wrapper records transfers and can allow a specified transfer immediately, refuse
it once or refuse it repeatedly. The tests check that reads wait at CCK1, writes
wait at CCK2 and idle phases issue no accesses. During a refusal, latches or
memory stay unchanged. Retries must keep the same transfer identity, and the
transfer must succeed exactly once. Fixtures that execute real instructions cover
long halves, address updates, RMW, prefetch, stack and exception transfers, MOVEM
and MOVEP. The suites count refusals and elapsed clocks separately. An earlier
successful access can still be followed by a transfer that waits.

```powershell
python tools/verify/verify.py test rust crate cpu
```

These tests run in ordinary crate selection and commit coverage. They do not
load SingleStep vectors or enumerate memory placements/DMA schedules. Production
MemoryBus and Agnus arbitration retain separate integration tests. The former
Cartesian suite, exclusive helpers and DMA/harness selectors are removed.
See [CPU wait coverage](../../Obsidian/Amiga/Design/Verification/CPU%20SingleStepTests.md#ordinary-cpu-wait-state-tests)
for the observation boundary.

---

## 3. Automated Architecture Rules Compliance

[`check/check_architecture.py`](check/check_architecture.py) runs source and
repository checks that cover file size limits $\le 800$ lines, forbidden
unwrap/expect calls, custom macros, path privacy, inlining attributes,
instruction layout, test organization, the 24 KiB root `AGENTS.md` limit, design-document links and approved
dependencies between workspace crates. It uses the Python standard library
and Cargo metadata, without compiling Rust. Commit and `check all` run
the complete set; `case` selects control names by literal substring:
```powershell
python tools/verify/verify.py check architecture
python tools/verify/verify.py check architecture case test_file_size_limits
python tools/verify/verify.py check architecture case test_workspace_crate_dependencies
```

`APPROVED_CRATE_DEPENDENCIES` in the architecture checker is the explicit table
of permitted direct workspace dependencies. Production (`normal`), test (`dev`)
and build dependencies are separate; an omitted kind allows none. Every workspace
crate needs an entry, including crates with no internal dependencies. The check
uses `cargo metadata --no-deps --offline --locked` to include inherited, renamed,
optional and target-specific declarations, even when their features or platforms
are inactive. Adding a permission requires a deliberate rule change. The checker
never derives permissions from the current manifests. Removing a dependency is
allowed.
External libraries and indirect paths through re-exports are outside this check.

The opcode micro-step coverage test uses the compiled CPU descriptor table and
lives in [`crates/cpu/tests/test_visibility.rs`](../../crates/cpu/tests/test_visibility.rs).
It runs with ordinary CPU tests. Formatting remains a separate `check formatting` gate.

---

## 4. Automatic Reports & Regression Tracking

The SingleStep test helpers save `summary.md`, `diff.md` and the suite results
in the [selected report directory](#saved-singlestep-reports). Open the Markdown
files to see saved suite totals and regression status. A filtered run can leave
older suite results in these reports. Check which suites were selected and when
their results were written before interpreting the totals.

```powershell
# Run sampled SingleStep tests for one opcode with live failure diagnostics
python tools/verify/verify.py test runner singlestep case test_add_b sample 50
```

- 🔴 **Regressions:** Tests that previously passed but now fail are highlighted with `⚠️ [REGRESSION DETECTED]`.
- 🟢 **Improvements:** Tests that previously failed but now pass are highlighted with `🎉 [PROGRESS / FIX]`.

---

## Hardware Capture References and Availability

The vAmigaTS reference assets remain under `ref_src/vAmigaTS/`. Tests can include
an ADF image or binary payload, a `test.retrosh` script describing configuration
and frame count, and a hardware reference capture. The former comparator used
716 x 285 RGB24 viewport captures (612,180 bytes).

The repository removed the execution runner, script handling, payload injection,
viewport extraction, comparison commands and the chipset throughput benchmark
that depended on them. Neither the commit nor milestone profile runs captures.
There is currently no manual capture CLI. A future workflow would need to run
a workload on the current emulator and use a validated method to compare its
output with the reference captures. The retained assets and historical
results do not establish a fresh execution.

External source provisioning remains available:

```powershell
./tools/bootstrap/bootstrap.ps1 -Sources
```

Provisioning does not restore execution or certify a capture comparison.

## Local integration

Use ordinary Git commands for the explicitly selected commit and merge. The old
`integrate` command, delivery coordinator and freeze/seal/publication records have
been removed. The [Git procedure](../../.agents/skills/TA-WF-Main-close-task/references/local-integration.md)
contains shared scope constraints. Before removing a worktree, preserve local
outputs with the [artifact tool](../artifacts/README.md), then use the unchanged
`tools/worktree.ps1`. Native case reports already stored in the primary checkout
survive there.

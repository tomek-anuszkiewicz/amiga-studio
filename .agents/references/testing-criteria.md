# Test design and review criteria

Use these shared standards for selected test design, implementation, audit or
review of tests and verification results. Changes to protected checks or
acceptance follow
[verification change authorization](protected-verification.md#protected-verification).
A report-only assessor never adds tests or starts missing measurements automatically.

## Test organization and isolation

Keep tests in the owning crate or tool's local `tests/` directory. Do not put
tests inline in production `src/` or create a global directory for component
tests. Name each test case for its scenario and expected result.

When you create, edit or rename a test file, check what each case exercises.
Group independent cases by source module. Split a file if it groups
independent cases for different modules. Reuse an existing file when it covers
the relevant module and behavior.

For tests focused on individual modules, prefer a subdirectory under `tests/`
that corresponds to their source subdirectory. For example, a test file for an
Exchange module in `src/shared/` can go in `tests/shared/`. Let the
cases you have determine which directories and files you need. Name a file
focused on one module `test_<module>.py` or `test_<module>.rs`. If several
files cover that module, add a suffix for the behavior each file exercises,
as in `test_<module>_<behavior>.py` or `test_<module>_<behavior>.rs`.

Keep cases that verify how modules work together in the same file. Put
cross-component tests in the crate or tool that owns the integration. Name
integration and end-to-end test files for the behavior they exercise.

Use the same criteria when reviewing test file changes. Flag groups of
independent cases that should be split by module.

Nextest runs ordinary Rust tests in separate processes. Design tests to run
in parallel. Isolate writable files and state so execution
order and overlap cannot affect another case. Read-only inputs may be shared.
If full isolation is impossible or disproportionately complex or costly, mark
the case for serial execution and record why it needs exclusive execution.
The [test runner contract](../../tools/verify/README.md#bounded-parallel-execution)
explains how the runner isolates processes, limits concurrency and runs tests
that need exclusive access.

## Scenario design

For Player changes, use scenarios that run within one native application
instance unless the engineer explicitly selects a multi-instance scenario.
Keep the approved browser duplicate-tab scenarios.

Use saves and build artifacts from the version under test. Exercise
compatibility with earlier saves or builds only when the engineer explicitly
selects it. Keep same-version close-and-reopen checks where persistence is
required.

Before proposing tests, match the approved requirements and affected chip or
module interactions to existing test inputs, assertions and other check results.
Where protection is missing, name the supported action or requirement and the
wrong result the current checks could accept. Choose a small set of scenarios,
each with a suitable test level, an independent expected result and a way to
observe it. Prefer to reuse existing behavioral or integration fixtures when the
alternative is a new framework. Do not set quotas for assertions, tests per function or
exhaustive scenario catalogues. Integration tests of the parent component may
cover thin declarations and forwarders.

For each proposed test, explain which current use, observed regression or
approved requirement it protects and what would happen if the behavior failed.
Include that explanation for tests of verification tools. Follow the
[scenario approval procedure](../skills/TA-WF-Step-design-tests/SKILL.md#scenario-approval)
when proposing additions.

A fixture may force a rare failure to make it repeatable. Identify the
conditions the fixture supplies, then identify which conditions can occur
through supported use or are covered by the approved requirement. Report the
demonstrated impact at its actual severity.
Propose coverage for a future use when the change introducing it is in scope.

Expected results come from a contract, specification, external reference or explicit
invariant. An implementation-generated baseline can establish stability or a
relative property, such as a result that stays the same when execution waits.
Establish absolute correctness against an independent expectation. Preserve
independent literal encodings when sharing a production constant would hide an
incorrect definition.

Use existing host APIs or snapshots for observations. A new runtime API solely for
a test needs a demonstrated observation gap and an intentional interface. Keep
intentional Host I/O or debugger controls even when only tests call them. Shared
setup belongs in local test helpers.

## Behavior and domain boundaries

Assert expected state, side effects, failures and unchanged state where relevant.
Merely executing a line or changing a test file is not behavioral protection.
Maintain production integration coverage when chips gate execution, transfer Chip
RAM, signal peers or compete for bus slots. A synthetic CPU bus does not establish
production bus or chipset scheduler correctness.

The four verification tiers cover isolated crate behavior, machine/debugger/GUI
integration, CPU reference vectors and whole-machine hardware captures. Capture
execution is currently unavailable. For each SingleStep vector it runs, the
harness compares final state, instruction clocks and timed bus transactions
with the JSON reference. The harness runs every eligible vector in the selected
instruction groups. Report harness limits explicitly. All comparison modes must retain the
required checks, and any skipped case without verification cannot count as a
success. The [CPU verification specification](../../Obsidian/Amiga/Design/Verification/CPU%20SingleStepTests.md)
defines the vector fields and explains what the harness observes and what its
results leave unverified.

For a CPU execution path absent from supplied vectors, design a handwritten
regression in `crates/cpu/tests/` with independent expectations. Check resulting
state and side effects, total CPU clocks and each observable bus access's CCK,
address, direction and value. Include wait-state retries when bus behavior changes.
Report any path the reference vectors leave unverified, even if related paths pass.

GUI tests distinguish behavior/integration assertions from visual confirmation.
Apply the [GUI criteria](gui-criteria.md) and reproduce the original interaction
before repair. Converter work instead follows its
[nested testing scope](../../tools/bootstrap/AGENTS.md#converter-testing).

## Coverage and adequacy assessment

In Implement Task, the implementer assesses changed behavior and test adequacy
using the reports from the selected instrumented run. The runner supplies
test and export outcomes and the report paths. In Verify Master, the tests
reviewer assesses the scenarios, fixtures and assertions, then reconciles that
assessment with ordinary results and gates.

When assessing coverage, compare `gaps.md`, `summary.json` and relevant
`coverage.json` entries from the named run with the production and test diff,
requirements and affected callers. Confirm the reports come from the suites,
build target and version of the source and tests you are assessing before
using them to identify functions and spans that did not run.
Read each test's independently expected result and assertion to identify which
incorrect behavior would make it fail. Consider existing tests that exercise
the relevant input and assert the required observation. For a deletion, check
the observable effect at a surviving caller, or explain why none survives.

Check measured suites, excluded harness cases, targets, conditional compilation,
instrumentation and stale object mappings before identifying a gap. Coverage
results from another target can explain a missing span when supplied. Aim to cover all
executable code. There is no global percentage gate. Before declaring readiness,
make sure tests protect reachable changed behavior and affected interactions
that the existing tests miss. Report pre-existing gaps outside the selected scope
separately. Keep them visible without adding exclusions or allowlists, narrowing
measurement or adding assertions that cannot catch a defect.

Apply the [approved implementation scope](../skills/TA-WF-Step-implement-change/SKILL.md)
when a coverage or review finding calls for a test change. Keep required
unresolved gaps visible. The implementer reassesses affected assertions and
the final report after the runner reruns the affected selection. A failed or
stale export leaves the measurement incomplete even when the tests passed.
For a separate assessment supplied with coverage, apply these same criteria.

For each uncovered area, distinguish a real reachable behavior gap from stale or
incomplete instrumentation, protection supplied by another measured suite, and
pre-existing out-of-scope work. Explain the missing scenario and independent
expected observation before recommending a test. High execution coverage with
weak assertions can still leave a protection gap. Do not manufacture tests for
unreachable code or add assertions that merely mirror the implementation.

## Review checks and results

When assigned to run tests, use the commands specified by the plan or selected
verification profile. For a focused check, use the package, suite, case or
vector group that exercises the affected behavior, with the
[verifier's command syntax](../../tools/verify/README.md#command-syntax). Confirm
the selected checkout has the required tools, fixtures and reference inputs.
If a prerequisite is missing, name it and identify which selection could not
run. For a review of supplied results, inspect their commands and inputs and
report missing results to the caller.

Identify which results come from behavioral tests, static architecture checks,
performance measurements and diagnostic traces. Put source-inspection checks
in verification tooling and measurements in benchmark targets. Keep generated
diagnostics, including the per-attempt timing report, ignored by Git. Preserve
the report locator and digest so the archived report's origin can be traced.
The timing report stays outside reusable gate artifacts. Confirm a gate passed
using the result of the gate itself.

When a change adds tests or alters how they run, use the original attempt's
timing report to check the affected suite. If the runner provides elapsed times
for individual cases, identify the slowest changed cases. Otherwise, report the
available suite or command elapsed time and state that case timing is
unavailable. Compare suite elapsed time with a comparable earlier run when
available. Report material increases or unexpected serial execution, including
the affected scope, execution mode and observed cost.
For an expensive Git scenario, distinguish the cost of building its starting
repository from Git calls made during the scenario. Reuse a prepared fixture
when it supplies the required starting state.

Match actual commands, exit statuses, acceptance criteria and output artifacts to
the selected scope. State what ran in this assignment and what an earlier
report shows. For each older result you use, identify its original inputs
and check which differences affect the conclusion, including changes to test
fixtures, build targets or acceptance criteria. Report failed, missing,
interrupted and unrun checks with their actual status. A passing test establishes
the observations its assertions checked for the inputs and configuration it
ran with. Base claims about commits, hardware, platforms and performance on
checks and records that support the claim for those inputs and conditions.
Keep writable targets isolated during tests.

The verifier selects commands but does not freeze inputs, cache acceptance or
require lifecycle transitions. Preserve useful local outputs before worktree
removal through the [artifact tool](../../tools/artifacts/README.md).

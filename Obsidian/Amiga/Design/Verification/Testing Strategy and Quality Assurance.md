---
title: "Amiga 500 Testing Strategy and Quality Assurance"
aliases: ["Testing Strategy", "QA Strategy", "Four-Tier Verification Architecture"]
tags: ["amiga", "design", "testing", "architecture", "qa"]
category: "Design"
subsystem: "testing"
status: "active"
created: 2026-09-14
updated: 2026-12-14
related: ["[General Architecture.md](../General%20Architecture.md)", "[CPU SingleStepTests.md](CPU%20SingleStepTests.md)", "[CPU Instruction Benchmarking.md](../Performance/CPU%20Instruction%20Benchmarking.md)", "[Machine Loop.md](../Machine%20Loop.md)", "[Platform Quirks and Invariants Catalog.md](../Platform%20Quirks%20and%20Invariants%20Catalog.md)"]
tracked_paths:
  - ".config/nextest.toml"
  - "crates/cpu_tests/tests"
  - "tools/verify"
  - "benchmarks/component_performance_reference.json"
  - "benchmarks/floppy_fps_reference.json"
  - "benchmarks/mixed_load_fps_reference.json"
  - "tests/fps"
  - "tests/kickstarts/manifest.json"
  - "tools/bootstrap/tests"
  - "tools/bootstrap/conversion/tests"
  - "tools/bootstrap/html-to-markdown/tests"
  - "tools/bootstrap/pdf-to-markdown/tests"
  - "tools/bootstrap/book-to-markdown/tests"
  - "tools/amiga-rag-mcp-server/tests"
  - "tools/artifacts/tests"
  - "tools/blep_generator/tests"
---

# Amiga 500 Testing Strategy and Quality Assurance

## Completion entry point

The engineer can run focused checks or select the `commit` or `milestone` profile.
Both forms of the commit profile run preflight quality checks, Clippy, the
production browser build, ordinary workspace Rust tests, the standard harness
and exactly one exhaustive SingleStep run in that order. They then run the
registered commit Python suites, starting with Artifact report, Verification CLI
and Workflow capture contracts. An empty standard harness fails commit selection.
The ordinary-only invocation includes the exhaustive SingleStep run. The
performance-only invocation uses retained ordinary results.

Both forms finish with all registered FPS cases in published order, followed by
every exact ID in the component inventory. Each case runs once in the first
batch. The verifier
prepares all required inputs and release artifacts before starting the first
case. The preparations include the authorized ROM, the pinned CPU assembler and
its guest program, the native engine and Game builds, the browser distributions
and tooling, the component executables, and writable disposable media where
required. Each case finishes warmup, observation, validation and reporting before
the next starts. Required builds, tests, coverage, checks, reviews and corrections
finish before timing. A failed, missing, interrupted or invalid prerequisite
blocks the affected measurements. Later independent checks and measurements
still run. Case-local failures and unverified results fail acceptance. A user
interruption stops measurement and retains completed results. A separate
recovery identifies why it ran and which evidence it replaces.

A standalone commit profile runs its own prerequisites and obtains fresh timing
evidence. A workflow with review or correction stages collects the same ordinary
results first and finalizes performance after its other obligations. When it also
requires milestone checks, those checks finish before timing. The workflow
identifies the candidate, ordinary results and reviews that authorize this
handoff. It reports success after both phases pass.

Windows MSVC release benchmarks use a qualified LLVM profile for
profile-guided optimization (PGO) and record its digest with the executable
identity. The verifier completes the independent cases
when a result falls outside its band. In the completed report it identifies
valid native FPS strictly below the lower bound and component time strictly
above the upper bound. These observations can inform the agent's decision to
refresh the profile. Faster out-of-band results still fail. Invalid timing,
invalid workloads and incompatible references provide no valid slowdown.

The standard commit invocation returns its measured verdict and leaves the
refresh decision to the agent. If the agent chooses a refresh, an explicit
recovery trains the affected groups once for the same candidate using the
full native workload recipe. It rebuilds with the provisional profile and
measures only the cases whose valid native results were too slow. The targeted
recheck uses the same approved references and reports whether those cases
recovered.

Full acceptance of a provisional profile still requires evidence for the
entire selection and the affected native release builds. Recheck cases whose
inputs changed, including Native Engine and Game when their executable changes
and Browser Mixed Load Engine when its native support executable changes.
Retain earlier evidence when its measured inputs still agree. Keep the
provisional profile isolated until the selected delivery workflow confirms
the required evidence.

When Windows MSVC settings have no compatible active profile, standalone
training produces a provisional profile from the full native workload recipe.
Qualification builds every supported native artifact with that profile and
records the source, compiler, artifact and profile identities. Explicit
installation checks that the evidence and candidate still match before
selecting the profile for normal release builds. Full commit verification
remains pending until its required checks and reference comparisons pass.
[Standalone profile qualification](../../../../tools/verify/README.md#qualify-and-activate-a-native-pgo-profile)

A component case warms up for 250 ms and observes one continuous interval of
2.5 seconds. For every verified batch boundary, use the first boundary at least
250 ms later. Both endpoints must lie in the interval. The case reports the
minimum execution time per verified unit across these windows. Reset, setup and
validation count toward elapsed wall time. The rate uses verified units and
execution time. An incorrect batch invalidates the run even outside the winning
window. The report retains the batch boundaries, counts and execution durations,
including the observations needed to reproduce the winning window.

Both performance groups retain the candidate and build identities, protocol,
fixtures, runtime, launch mode, workload checks and reference verdicts. A valid
comparison requires an approved reference with compatible workloads, units,
protocol and execution settings. Component reports can record the benchmark
source fingerprint as evidence. Eligibility for reference comparison follows
the workload checks and does not require the source fingerprint to match.
The approved Windows MSVC measurements are recorded in the existing FPS
and component reference files. The FPS files also contain the approved browser
measurements. Focused acceptance and the complete verifier use the same files
for both stored and provisional profiles. A native reference requires
compatible PGO build settings. The recorded profile digest identifies the
profile that produced the observation for evidence reuse.

The bands include both endpoints. FPS uses a 5% band in fields per second and
the CPU round trip uses a 10% band in time per verified unit. New references
require explicit approval after independent calibration starts.
[Mixed Load FPS reference](../../../../benchmarks/mixed_load_fps_reference.json) ·
[Floppy FPS reference](../../../../benchmarks/floppy_fps_reference.json) ·
[Component performance reference](../../../../benchmarks/component_performance_reference.json)

Bare `python tools/verify/verify.py commit` runs all ordinary workspace
Rust tests under coverage, including integration tests, and excludes the separate
`cpu_tests` package. `test coverage workspace` measures the same Rust
selection. `test coverage crate NAME` measures one whole ordinary package and
rejects suite, case and exact filters. `commit --no-coverage` runs the same
ordinary Rust population once through `cargo nextest run --no-fail-fast
--workspace --exclude cpu_tests` with the existing configuration, default
profile and zero retries. It fails if the selection is empty, keeps the
selected-manifest dependency diagnostics during compilation and performs no
coverage setup, counter processing or export.
This option applies only to `commit`. Verify Master uses it when the full
profile is due. A further reduction in execution or measurement requires
explicit approval and an update to this specification.

Workspace, tier and focused crate diagnostics use Nextest for ordinary Rust
tests. Stable Cargo runs eligible doctests separately. The workspace diagnostic
selects every workspace package, including the SingleStep aggregate, which
runs all eligible vectors under the Cargo test profile. The commit profile
runs the standard CPU harness in Nextest before the exhaustive SingleStep
execution under the verification profile.
[Verification command reference](../../../../tools/verify/README.md#command-syntax)

The ordinary workspace tests include the native Kickstart catalog case. It
checks the displayed recognition and support labels and the bytes loaded at
startup. The case requires an authorized local `tests/kickstarts/kickstart-1.3.rom`
matching the [tracked fixture manifest](../../../../tests/kickstarts/manifest.json).
A missing or unreadable image fails the test. The Mixed Load FPS engine
measurements run without a Kickstart ROM.

The milestone profile starts with the workspace scan for potentially unused
public Rust functions. It then runs Bootstrap contracts, Graphify contracts, Conversion contracts, HTML
conversion contracts, PDF conversion contracts, Book review contracts and RAG
MCP contracts once each in that order. On Windows, Workbench, X-Copy DOSCOPY with
Verify, and Vigilante follow in that order. The [Windows floppy test guide](../../../../tests/apps/README.md)
lists the required media and the approved Vigilante reference.
The profile then builds the production browser application and a separate build
with test-only access to the machine state. Both builds must succeed before the
visible Chromium disk write-back and worker runtime suites run. The disk suite
uses Player packages built with test ROM and disk inputs. The packages enable
machine state observation for assertions about emulation. Guest recordings use
the normal disk and IndexedDB persistence paths. The suite also checks the production
demo separately. [Disk write-back suite](../../../../tests/e2e/browser_disk_write_back/README.md)

The browser worker suite serves the production application and checks ordinary
and delayed startup, shared memory and idle notifications. It uses test packages
for additional observations. [Worker runtime suite](../../../../tests/e2e/browser_worker_runtime/README.md)

The engineer can also run the complete CPU vector suite or focused benchmarks independently.
The engineer must authorize committing,
publishing and closing the task. They can ask to close and publish the
work in the same request.
The whole-machine capture comparator is unavailable to either profile.
Verify Master includes a full English operation. Select a standalone scan
through `python tools/verify/verify.py check english`.

Each profile uses the same command selection across Git states, including clean
checkouts. A missing Python suite directory fails selection for its owning
profile. A failed Python suite fails that profile. The verifier still runs later
independent checks. Use `--plan` with either profile to preview its commands
without running checks, preparing media or writing reports. The
[verification reference](../../../../tools/verify/README.md#completion-verification)
defines the commands, environment requirements and failure handling.
The engineer can run all registered Python suites with `test python`.
`test python changed` [selects suites based on changed inputs](../../../../tools/verify/README.md#selection-from-changed-inputs),
including staged changes, unstaged changes, new nonignored files and both
paths of a rename.

- During implementation, the verifier runs the selected whole ordinary
  packages once with coverage instrumentation to record both test outcomes and
  which code the tests execute. Each measurement has a separate report
  directory and identifies the packages, current source and build target. The
  tests reuse one instrumented Cargo build per checkout. Coverage associates
  counters with their producing programs and uses each program's counters
  and mappings for its LLVM export. The final report combines source-level
  results from those exports, counts each execution once and retains
  uncovered regions and source columns.
  The implementer reads the report alongside the changed code and test
  assertions to assess which required behavior the tests protect. Execution counts show which code the run reached. The
  expected result and assertions show which wrong behavior the test would catch.
  Coverage has no percentage gate. Verify Master uses ordinary tests and
  independent review of scenarios and assertions. The
  [coverage criteria](../../../../.agents/references/testing-criteria.md#coverage-and-adequacy-assessment)
  govern implementation assessment. The [coverage reference](../../../../tools/verify/README.md#coverage-guided-testing)
  defines the diagnostic measurements and artifacts.
- Failed, missing, interrupted or invalidated groups cannot count as passed.
  The caller keeps the tested source and execution conditions stable and reports
  interference. The final verdict applies to the complete selected candidate.
  A workflow can recover performance evidence one case at a time, including
  from a finished batch with unverified cases. Keep the original acceptance
  report with every outcome, raw observation and source identity. Identify
  the later candidate, actual differences, original selection, and affected
  build and source dependencies, verification policy, fixtures, protocol,
  environment and references. Confirm the integrity and validity of each
  case's observations against its measured inputs. Compare those observations
  again for comparison-only changes. Measure again only when a case's observations are
  invalid, unavailable, insufficient for the current comparison or were
  collected with changed measured inputs. Keep each resulting outcome in the
  new report. The batch passes only when every required case passes.
- For integrated work, the main session identifies the delivered commit range and
  any selected working changes, including merge resolutions. Checks and reviews
  run in the selected checkout. Ordinary Git integration follows the
  [integration procedure](../../../../.agents/skills/TA-WF-Main-close-task/references/local-integration.md),
  without a frozen comparison copy, publication control record or commit bridge.
- Generated timing reports show how long the work took. Timing data cannot
  certify a pass. A passing verdict requires valid results from the selected
  checks. Build caches may remain. Stale coverage objects and saved SingleStep
  totals cannot establish that the verifier ran the current sources or the
  requested selection.
- Full formatting, Clippy, architecture, hardware/code and frontmatter
  gates remain required by the commit profile. Source discovery for quality checks
  includes production and test JavaScript callers. The production Wasm build
  retains its Nightly shared-memory configuration and lint-warning failure policy.
- The verifier keeps per-run coverage inputs and reports together and reuses a
  separate instrumented build target. The caller isolates shared writable
  build outputs across concurrent runs. After an interruption, the caller
  confirms that earlier processes have ended before reusing the build target.
  The operation uses no lifecycle or Git hooks. The
  [execution reference](../../../../tools/verify/README.md#bounded-parallel-execution)
  defines scheduling and failure handling.

When selected, [behavior review](../../../../.agents/skills/TA-WF-Step-review-behavior/SKILL.md)
checks specification compliance within its
assigned scope. A whole-stage parity assignment also covers affected code
and interactions that the change left untouched. It includes a static
comparison of semantics across the full workspace. Results from the broader
review can satisfy overlapping scoped requirements if it checks the same
requirements. A static pass alone cannot establish semantic parity.

When selected, [documentation review](../../../../.agents/skills/TA-WF-Step-review-docs/SKILL.md)
checks whether documents retain source-backed knowledge and respect approved
requirements. It also audits links and metadata throughout the Design vault.

The verifier runs the automated checks. [Independent reviewers](../../../../.agents/references/review-common.md)
perform these assessments and report findings within the selected scope.
Repairing findings, running later workflow stages, condensing diary history
and removing completed roadmap items each require their own request. The caller
cannot report readiness while required check results
or review records are missing, even if they did not request repairs.

Each FPS case ID identifies one workload, group and platform. The following
table gives the presentation order. Filtered lists and combined reports retain
the relative order of the selected rows.

| Case ID | Suite | Group | Platform | Workload |
| --- | --- | --- | --- | --- |
| MX-FPS-01 | Mixed Load | engine | native | Uncapped machine loop |
| MX-FPS-02 | Mixed Load | game | native | Native Game at 4x |
| MX-FPS-03 | Mixed Load | engine | browser | Uncapped worker |
| MX-FPS-04 | Mixed Load | game | browser | Browser Game at 4x |
| FL-FPS-01 | Floppy | engine | native | Read |
| FL-FPS-02 | Floppy | game | native | Read |
| FL-FPS-03 | Floppy | engine | browser | Read |
| FL-FPS-04 | Floppy | game | browser | Read |
| FL-FPS-05 | Floppy | engine | native | Write |
| FL-FPS-06 | Floppy | game | native | Write |
| FL-FPS-07 | Floppy | engine | browser | Write |
| FL-FPS-08 | Floppy | game | browser | Write |
| FL-FPS-09 | Floppy | engine | native | Disk inserted, motor stopped |
| FL-FPS-10 | Floppy | engine | browser | Disk inserted, motor stopped |
| FL-FPS-11 | Floppy | engine | native | Disk inserted, motor spinning |
| FL-FPS-12 | Floppy | engine | browser | Disk inserted, motor spinning |
| FL-FPS-13 | Floppy | engine | native | Disk ejected, motor spinning |
| FL-FPS-14 | Floppy | engine | browser | Disk ejected, motor spinning |

The FPS command takes a suite or case ID and a required `engine`, `game` or
`all` group. A case ID selects its one platform with its own group or `all`.
It accepts an omitted platform, its own platform or `all`. An opposing
platform or group fails selection. The `floppy_fps` suite defaults to the
seven native cases. The `mixed_load_fps` and `all` suites default to both
platforms. The existing suite and platform spellings remain available.

The commit profile selects all cases in this order on both platforms. The
milestone profile ends with browser integration. MX-FPS-03 verifies equivalent
guest work against MX-FPS-01 at a fixed field count. The comparison covers
guest counters, color clocks, program counter and emulated geometry. For a
focused selection without MX-FPS-01, identify the native observation separately
as supporting evidence.

For Game, validate the size and SHA-256 of
`tests/kickstarts/kickstart-1.3.rom` against the
[tracked fixture manifest](../../../../tests/kickstarts/manifest.json) before
timing. Boot the expected workload. Keep native Game and browser Game in
the foreground at 4x and the headless browser engine and native engine uncapped.
Observe focus, input interruption, renderer, viewport stability, session and
speed through warmup and timing. Require compatible release toolchain and
runtime settings, including the browser launch mode, and record a local release
build override as unverified. Game comparisons include the graphics backend
and display scale. Reject a Game peak of 190 FPS or higher.

For native Mixed Load Game, wait for steady foreground focus before starting
the guest, including when the operating system refuses the activation request.
After steady focus, a loss of window focus or foreground status or actual
delivered input interrupts the run. Pointer movement counts when the window
still has focus. Initial cursor placement and repeated positions allow the
run to continue. Report an initial focus timeout, delivered input and focus
loss with the stage observed by Game. A process timeout without a Game
result leaves the stage unknown. Invalid boot or progress evidence, guest
faults and changed display settings also prevent acceptance.

After the case's warmup, record the initial field boundary and each completed
field boundary for one continuous 24-second interval. Use the emulator's or
browser worker's monotonic clock before presentation. For each boundary, use
the first one at least one second later. Divide the number of fields between
them by their wall time and report the highest unrounded rate. Include both
endpoints of the observation interval. Finish the field that reaches or
crosses the interval end. Use an overshooting field for validity evidence
and exclude it from the window search. An incomplete trace or the absence of
a complete window leaves the result unusable.

Floppy cases settle before observation. Transfer cases require progress and
zero faults in both halves. Idle cases check the expected drive state at
the boundaries. Check the write count where applicable, the entire expected
scratch sector, and the surrounding pristine image. Game writes must complete
publication through the application save path. Reports identify interruptions
and omit pointer coordinates, input content and private paths.

Engineers continue to assess graphical output and other pacing behavior manually. Independent CPU, chip, bus, input, host-lifecycle,
display-state and continuation tests remain available. Audio captures still
have spectral and attachment acceptance limits.

Checks still need to establish input freshness with physical controllers and
execution on Linux and macOS. The roadmap places broader display comparisons under native
disk verification and the later subsystem suites.
[Interactive input checks](../../../../ROADMAP.md#task-8-2) · [Native disk verification](../../../../ROADMAP.md#native-disk-verification)

### Roadmap and milestone completion

The engineer chooses which milestone work to close and what verification it
requires. The report identifies completed and unfinished behavior and records the tests,
semantic assessments, documentation, diary and roadmap work actually done.
A passing test profile alone cannot establish that all intended behavior is
complete. Keep unfinished requirements when removing completed roadmap work.
If the engineer selects a stage-wide assessment, review interactions throughout
the stage. Checking only changed files cannot establish that wider coverage.

Select the independent source reviews that cover the delivered change. Start
each review when its inputs are available on local master. Compare its findings with
ordinary test and gate outcomes. After either corrective pass, repeat the
affected checks and review, and identify which earlier results still apply.
Record the exact master commit in the task plan once every check required for
the change has passed and the required review results and decisions about
findings apply to that commit.
Include any findings explicitly accepted for that scope.

Before archiving the task, confirm that the verified commit on local master
includes the task's changes and fixes. When the engineer asks to close the
task, the agent archives its results and plan, then follows the
[procedure for removing task worktrees, branches and plan copies](../../../../.agents/skills/TA-WF-Main-close-task/SKILL.md#keep-the-final-plan-and-clean-up-selected-resources)
and refreshes the project graph on final local master. If publication was
requested, the agent confirms that the verified commit reached the selected
remote branch before removing those resources. If the graph refresh fails
later, any earlier removals and publication still stand.
The report identifies the checkout, commit and working files the project
graph used, along with any limits on its freshness or parser coverage. The
project graph covers supported project source and package manifests that
Graphify parses for dependencies. Use Obsidian or the Amiga RAG for documents.
[Verify Master](../../../../.agents/skills/TA-WF-Main-verify-master/SKILL.md) ·
[Close a task](../../../../.agents/skills/TA-WF-Main-close-task/SKILL.md)

Use [Verify a milestone and remove its roadmap item](../../../../.agents/skills/TA-WF-Main-close-milestone/SKILL.md)
to run the full milestone profile, remove the selected completed roadmap item
after the checks pass and compact its settled diary history through
[diary compaction](../../../../.agents/skills/TA-WF-Step-compact-diary/SKILL.md).
The agent then uses [Report Word Usage](../../../../.agents/skills/TA-WF-Step-report-word-usage/SKILL.md)
to rank unusual words in the final project documentation, assess their use in
context and suggest vocabulary exclusions. The test profile keeps its existing
checks, and word frequency places no condition on closing the milestone. The standalone
`verify.py milestone` command runs tests; the milestone skill includes the report.
Ordinary task commits require neither changelog entries nor diary compaction.
Use the [artifact tool](../../../../tools/artifacts/README.md) to preserve useful
test reports and other local outputs before removing the task worktree.

## 1. Architectural Purpose & Testing Pyramid

Each of the four tiers checks specific properties using its own fixtures and
assertions. A passing result establishes only those properties. Ordinary
crate and integration tests, external CPU vectors and ordinary CPU wait
checks are available. Whole-machine capture execution requires a future
entry point. The emulator's runtime code and external test suites remain
separate.

```mermaid
graph TD
    classDef t1 fill:#1e3a5f,stroke:#4f9da6,stroke-width:2px,color:#ffffff;
    classDef t2 fill:#2d1b4e,stroke:#9d4edd,stroke-width:2px,color:#ffffff;
    classDef t3 fill:#3b1e36,stroke:#f72585,stroke-width:2px,color:#ffffff;

    subgraph Tier1["Tier 1: Isolated Unit Tests (L1 — Fast, Microsecond Scope)"]
        U1["Existing Crate Suites<br/><code>crates/cpu/tests/</code><br/><code>crates/config/tests/</code>"]:::t1
        U2["Existing Module Suites<br/><code>crates/disassembler/tests/</code><br/><code>crates/physical_memory/tests/</code>"]:::t1
        U3["Isolated Behavior<br/>Only where retained tests assert it"]:::t1
    end

    subgraph Tier2["Tier 2: Headless Multi-Crate Integration Tests (L2 — Subsystem Orchestration)"]
        I1["Machine Loop Integration<br/><code>crates/machine_loop/tests/</code><br/>(DMA contention, interrupts, reset, save states)"]:::t2
        I2["Debugger & Tooling Orchestration<br/><code>crates/debugger/tests/</code><br/>(Binary execution, temporal rewind, stepping)"]:::t2
        I3["Headless Developer Studio UI<br/><code>crates/gui/tests/test_interactions.rs</code><br/>(Full egui frame passes, keyboard, hex editing)"]:::t2
        I4["Motherboard Bus Routing<br/><code>crates/memory_bus/tests/</code><br/>(Address dispatch & register wiring)"]:::t2
    end

    subgraph Tier3["Tier 3: CPU Reference Vectors (L3)"]
        V1["Generated SingleStepTests<br/><code>crates/cpu_tests/tests/test_singlestep.rs</code>"]:::t3
    end

    V3["Tier 4: vAmigaTS Whole-Machine Captures<br/><code>Execution entry point unavailable</code>"]:::t3
    A1["Repository Architecture Gate<br/><code>tools/verify/check/check_architecture.py</code>"]:::t1
    Tier1 --> Tier2
    Tier2 --> Tier3
    Tier3 --> V3
```

---

## 2. Unit, Integration, and CPU/Bus Verification

Ordinary CPU tests use PhysicalMemory and a small wrapper that records transfers.
They check the phase in which the CPU waits, stable retries, the delay it counts
and transfer side effects. Their scope excludes SingleStep vectors and DMA
schedules. The [CPU wait-state tests](CPU%20SingleStepTests.md#8-ordinary-cpu-wait-state-tests)
run with the ordinary CPU crate tests. Separate tests cover production arbitration.

### Tier 1: Isolated Unit Tests (L1 — Fast, Unit Scope)
- **Scope**: Single crate, single module in complete isolation. Zero multi-chip machine state.
- **Execution Speed**: Depends on the remaining selected crate suites.
- **Execution Command**: `python tools/verify/verify.py test rust unit`
- **Responsibilities**:
  - Bitwise operations, register reads/writes, wrapping arithmetic, and state transitions.
  - Disassembler opcode parsing, effective address modes, and Fibonacci branch heuristics ([`crates/disassembler/tests/`](../../../../crates/disassembler/tests)).
  - CPU instruction, memory, wait-state, and exception behavior ([`crates/cpu/tests/`](../../../../crates/cpu/tests)).
  - Configuration and physical memory behavior ([`crates/config/tests/`](../../../../crates/config/tests), [`crates/physical_memory/tests/`](../../../../crates/physical_memory/tests)).

Custom-chip and peripheral tests should use isolated fixtures to check
register behavior, algorithms and boundary conditions against expectations
drawn from the HRM. Production-machine integration tests establish only the
cross-chip interactions they assert. [Native disk verification](../../../../ROADMAP.md#native-disk-verification)
extends component coverage by checking machine outputs for selected original
ADF programs against independent expectations.

The [BLEP generator tests](../../../../tools/blep_generator/tests/) cover the
numerical helpers and regenerate all four PAL curves in an isolated directory. They compare every CSV sample with the
accepted files under [`tools/blep_generator/output/`](../../../../tools/blep_generator/output/).
This regression check preserves the accepted curves without network access
or WinUAE sources. Checking hardware accuracy would require comparing the
generated curves with measurements from a physical Amiga.

To produce a comparison chart, supply a WinUAE table to the
[generator](../../../../tools/blep_generator/README.md).

### Tier 2: Headless Multi-Crate Integration Tests (L2 — Subsystem Orchestration)
- **Scope**: Multi-crate interaction, bus routing, and system loop orchestration.
- **Execution Command**: `python tools/verify/verify.py test rust integration`
- **Primary Integration Hubs**:
  1. **Machine Loop Nexus ([`crates/machine_loop/tests/`](../../../../crates/machine_loop/tests))**:
     - Step the production machine in CCKs and check CPU progress, bus wait states, register propagation, and DMA contention.
     - Drive Copper, Blitter, Denise, and Paula through machine-visible registers and Chip RAM; check their memory, display, audio, and interrupt effects.
     - Check `DMACON` gating, cross-chip action and signal routing, interrupt priority, and keyboard-to-CIA-to-CPU delivery.
     - Check cold and warm reset, the CPU RESET instruction, RTC stepping, and machine-state save and restore.

#### The 4-Question Integration Checklist (When Tier 2 Tests are Mandatory)

Whenever any custom chip, coprocessor, peripheral device, or interrupt line is added, modified, or refactored:
1. **Control & Strobe Mutation:** Does changing register bits (e.g. `DMACON`, `INTENA`, `COPCON`) gate or trigger execution?
2. **Autonomous Memory Transfer:** Does the subsystem read or write Chip RAM over multiple CCK cycles (Copper, Blitter, Denise, Audio, Floppy)?
3. **Cross-Chip Signal & Interrupt Routing:** Does the subsystem raise an interrupt line, latch status, or send electronic signals to other chips (Paula -> CPU, Agnus -> Denise, CIAs -> CPU)?
4. **Hardware Contention & Wait States:** Does the subsystem compete for Chip RAM slots or stall the CPU?

If any answer is **YES**, identify integration protection for that coordination. Reuse or extend an existing production fixture; add a test only for a demonstrated gap. A module change does not by itself require another test file. Expected results and runtime observation interfaces follow [testing criteria](../../../../.agents/references/testing-criteria.md).

#### The 4 Standardized Integration Test Archetypes

1. **Archetype A (Autonomous Progress):** Setup registers/memory -> trigger strobe -> step $N$ CCKs -> assert mutated Chip RAM buffer.
2. **Archetype B (Signal Escalation & CPU Autovector):** Trigger event -> step CCKs -> assert CPU IPL escalation and PC vector branch.
3. **Archetype C (DMA Gatekeeping):** Step with DMA bit set (assert progress) -> step with bit or master `DMAEN` cleared (assert zero progress).
4. **Archetype D (Contention & Concurrency):** Run active Chip RAM transfer -> assert CPU wait states on Chip RAM alongside zero wait states in Fast RAM.

#### Custom Chip Whole-Machine Verification Matrix

| Custom Chip | Integration Behavior to Verify |
| :--- | :--- |
| **Copper** | List execution, beam `WAIT`, `MOVE` to `COLOR00`, DMACON enable/disable, Level 3 IRQ, `SKIP` condition, `CDANG` danger mode |
| **Blitter** | 2D copy & fill in Chip RAM, `BLTSIZE` start, Level 3 `_BLITINT` assertion, CPU bus lockout, Blitter Nasty vs Fast RAM immunity |
| **Denise** | 32-color batch mutation, sprite vertical window, `SPRxDATA` arming, DMA toggling, 1-plane bitplane fetch, display window clipping |
| **Paula** | Audio DMA playback (buffer restart qualifier [`AUD0DSR`](../DMA.md#paula-request-framing-and-state-ownership)), period scaling, sample buffer generation, [level 4 `AUD0` interrupt](../Interrupts.md#register-and-priority-contract) (`INTREQ` bit 7), multi-interrupt IPL 1-6 arbitration, INTENA masking |
| **DMA Arbiter** | Bitwise SET/CLR in `DMACON`, master `DMAEN` global halt, 1-2 CCK electronic delays, open bus `$FFFF` |
| **CIAs** | Keyboard serial shift to CIA-A `SDR`, Timer A/B underflow Level 2/6 IRQs, horizontal TOD (CIA-B), vertical TOD 50 Hz tick (CIA-A) |


The debugger, GUI and MemoryBus crates each contain their own integration
suites. Each suite establishes only the interactions its tests assert.
The debugger tests check program loading, instruction stepping, breakpoints and
execution trace storage.
Debugger history stores CPU states. Rewinding the full machine remains future work.
[Program loading](../../../../crates/debugger/tests/test_loader.rs),
[Instruction stepping and breakpoints](../../../../crates/debugger/tests/test_stepping.rs),
[Session behavior](../../../../crates/debugger/tests/test_session.rs),
[Trace storage](../../../../crates/debugger/tests/test_trace.rs),
[CPU state history](../../../../crates/debugger/tests/test_temporal.rs),
[GUI](../../../../crates/gui/tests/),
[MemoryBus](../../../../crates/memory_bus/tests/)

### Tier 3: Generated CPU Reference Vectors and Verification Harness (L3)
- **Scope**: CPU state, instruction clocks and timed callbacks against external 68000 vectors. Ordinary crate tests own focused waiting invariants.
- **Execution Commands**: `python tools/verify/verify.py test cpu singlestep` runs the complete vector suite. Add `case FILTER` to select instruction groups.
- **Key Verification Suites**:
  - **Tom Harte SingleStepTests ([`crates/cpu_tests/tests/test_singlestep.rs`](../../../../crates/cpu_tests/tests/test_singlestep.rs))**: Every executed vector compares state, instruction clocks and timed bus callbacks. The harness checks all eligible vectors in its selected groups. The specification defines the callback and state-comparison limits (see [CPU SingleStepTests.md](CPU%20SingleStepTests.md#12-input-scope-and-complete-verification)).

Repository architecture checks are a separate gate, implemented in
[`tools/verify/check/check_architecture.py`](../../../../tools/verify/check/check_architecture.py).
`verify.py check architecture [case FILTER]` runs source and repository inspection
without compiling Rust. Commit verification runs the complete set of architecture checks.
The compiled opcode descriptor coverage check remains in
[`crates/cpu/tests/test_dispatch_table.rs`](../../../../crates/cpu/tests/test_dispatch_table.rs)
and runs with ordinary CPU tests.

---

## 3. Tier 4: Whole-Machine Hardware Capture Verification

Whole-machine verification should load an executable hardware workload and run
it for the specified number of frames. It should then extract the rendered
716 x 285 RGB24 viewport and compare it with the vAmigaTS reference images
using a validated method.

Whole-machine capture execution and comparison are still unavailable. The
roadmap tracks them under [external hardware verification](../../../../ROADMAP.md#external-hardware-verification).
Both completion profiles exclude whole-machine hardware captures. The commit
profile measures host execution of its selected emulated workloads.

A requested integration sweep uses the available production machine tests.
Classify failures by observed mechanism, repair demonstrated causes, and rerun
the affected tests. A passing crate or CPU suite cannot substitute for the
missing hardware comparison.

## 4. Diagnose Mechanisms Before Consolidating Fixes

A timing offset or local condition that makes a test pass can conceal the
wrong bus phase, signal propagation or state transition. Isolate and reproduce
the failure and determine what causes it before extending the fix. Investigate
a shared cause when the failure observations point to one. Unrelated defects can
have separate hardware explanations. Keep justified state-machine conditions
when removing temporary patches that compensate for the defect.

When exploratory changes accumulate, compare symptoms, patch locations, and
applied mechanisms to determine whether they share an upstream cause. Scope,
reproduction and reference conflicts follow
[defect procedure](../../../../.agents/skills/TA-WF-Step-implement-change/references/defect-resolution.md) and
[spec-compliance.md](../../../../.agents/references/spec-compliance.md).

---

## 5. Choose Checks for the Changed Behavior

The table shows what each check can establish and what it requires. Use it to
choose only the existing checks that apply to the actual change. Follow the
triggers above for commit and milestone profiles.

| Level | Verification Tier | Primary Tool / Command | Pass Criteria |
| :---: | :--- | :--- | :--- |
| **L1** | **Crate Behavior** | `python tools/verify/verify.py test rust crate <crate>` | Selected behavior and failure-mode assertions pass |
| **L2** | **Production Integration** | `python tools/verify/verify.py test rust crate machine_loop` | Existing or extended fixtures protect the affected coordination |
| **L3** | **CPU Vectors and Synthetic Contention** | `python tools/verify/verify.py test cpu singlestep` | Selected vectors pass state, clocks and timed bus comparisons; limits reported |
| **L4** | **Whole-Machine Captures** | Unavailable; needs a future execution and comparison entry point | Hardware workload and expected capture comparison |
| **Separate gate** | **Architecture and Quality** | Relevant `check` command. Run the full profile after commit during final master verification. | Static constraints pass; source review remains necessary |

---

## 6. Structural Conventions & Invariants

The [testing criteria](../../../../.agents/references/testing-criteria.md) govern
where external suites go and which behavior they must protect. Use `test_`
names for test files and subdirectories for shared helpers.

The [architecture checker](../../../../tools/verify/check/check_architecture.py)
enforces naming and configured production file limits and requires existing
suites to be executable. The [architecture criteria](../../../../.agents/references/architecture-criteria.md)
guide reviewers in checking whether each component's responsibilities belong
together. The architecture gate's required suite filenames
are a structural check and do not require a new file for every module. To assess
behavioral coverage, evaluate each fixture's independently expected behavior
and failure modes.

---

## 7. Automated Verification Tooling

| Tool / Script | Purpose | Enforcement Layer |
| :--- | :--- | :--- |
| [`tools/verify/verify.py`](../../../../tools/verify/verify.py) | Canonical commit/milestone quality gate and diagnostic frontend (`test rust`, `test python`, `test fps`, `test runner`, `check`, `runner`). | Explicit agent/developer command & CI |
| [`tools/verify/check/check_architecture.py`](../../../../tools/verify/check/check_architecture.py) | Python checks validating source constraints, test naming and retained required suite files; passing them does not prove behavioral coverage. | `verify.py check architecture` & commit verification gate |
| [`tools/verify/check/audit_code_quality.py`](../../../../tools/verify/check/audit_code_quality.py) | Checks dead code, test-only code and accessor conventions. Observed-caller visibility suggestions are advisory because external public API use is outside the repository scan. | `verify.py check code` & commit verification gate |

---

## 8. Related Architecture Specifications

- [General Architecture.md](../General%20Architecture.md): Amiga 500 system block diagram and crate dependencies.
- [Machine Loop.md](../Machine%20Loop.md): Machine loop cycle stepping, reset sequencing, and interrupt arbitration.
- [CPU SingleStepTests.md](CPU%20SingleStepTests.md): Verification against software-generated instruction reference vectors.
- [CPU Instruction Benchmarking.md](../Performance/CPU%20Instruction%20Benchmarking.md): Host performance measurement framework and retained comparison baselines.
- [Platform Quirks and Invariants Catalog.md](../Platform%20Quirks%20and%20Invariants%20Catalog.md): Centralized master catalog of hardware idiosyncrasies and anti-tamper invariants.

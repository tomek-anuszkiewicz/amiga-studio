# Task workflow and skills

This guide shows how to implement an approved plan, verify the result and close
the task. Each linked `SKILL.md` explains what the skill needs, what it does and where
it stops. [AGENTS.md](../../AGENTS.md) defines authorization and assignment
rules. The [agent role guide](../../.codex/agents/README.md) explains who
performs each kind of work.

The engineer can select one operation or authorize a sequence in ordinary
language. The session uses the skill descriptions and how the engineer
requested the operation to choose the applicable skills. When the engineer
authorizes a sequence, follow the order shown by the arrows. Each operation reports what happened.
Stop dependent work if a required check fails or required evidence is missing.
Findings alone do not expand the authorized scope.

## Task overview

The engineer can plan a change, execute an existing approved plan or select
a later operation directly. The arrows below apply only when the engineer
authorizes the next stage. A request to [close and publish a task](#close-task)
also authorizes pushing the selected work. To verify and remove a completed
roadmap item, use [Close milestone](#close-milestone).

```mermaid
flowchart TD
    Request["Plan a change"] --> Plan["TA-WF-Main-plan-change"]
    Plan --> Ready["Plan with test design"]
    Ready --> Execute["Engineer requests execution of the approved plan"]
    Existing["Previously approved plan"] --> Execute
    Execute --> Implement["TA-WF-Main-implement-task"]
    Implement --> Result["Unstaged changes, test outcomes and applicable coverage assessment"]
    Result -->|Delivery authorized and required implementation evidence complete| Commit["TA-WF-Main-commit-changes"]
    Commit --> Integrated["Selected changes on local master with the resulting SHA and applicable evidence"]
    Integrated -->|Final verification authorized| Verify["TA-WF-Main-verify-master"]
    Verify --> Passed{"Required evidence and reviews pass?"}
    Passed -->|Yes, closure authorized| Close["TA-WF-Main-close-task"]
    Passed -->|Required issue remains| Decision["Report the issue and retain task resources"]
```

## Main operations and their component skills

Component skills can also be selected independently.

### Plan change

[TA-WF-Main-plan-change](TA-WF-Main-plan-change/SKILL.md) assigns one planner
to create or amend the plan and use
[TA-WF-Step-design-tests](TA-WF-Step-design-tests/SKILL.md) in the same
assignment. The planner puts the change, acceptance criteria, scenarios and
expected observations in one draft or one requested plan file. On amendment,
they reconcile affected scenarios and retain applicable IDs. For a saved plan,
the main session ends the operation with one wording pass by `TA-doc-updater`
on the plan and its scenarios together. The main session keeps
[task status](../references/workflow-contract.md#task-status-in-the-primary-plan)
in the primary plan, including when work resumes or a status question changes
its conclusion.

### Implement task

[TA-WF-Main-implement-task](TA-WF-Main-implement-task/SKILL.md) resolves the
approved plan and destination and verifies the registration file in the primary
checkout. The implementer writes the change and tests. The runner executes the
assigned selection and returns test outcomes and any same-run coverage reports
for the implementer to assess.

```mermaid
flowchart TD
    Inputs["Resolve the approved plan, scenarios and destination"]
    Inputs --> Register["TA-WF-Step-register-execution<br/>Verify the registration file in the primary checkout"]
    Register -->|Registration verified| Checkout{"Does the selected checkout need provisioning?"}
    Register -->|Registration could not be verified| Report["Report the obstacle and completed work"]
    Checkout -->|Yes| Provision["TA-WF-Step-start-plan<br/>Create worktree and place required inputs"]
    Checkout -->|No| Existing["Use the governing plan in the authorized existing checkout"]
    Provision --> Assign["Check plan inputs and assign TA-WF-Step-implement-change"]
    Existing --> Assign
    Provision -->|Preparation failed| Report
    Assign --> Implement["Implement the change, format Rust edits and inspect the diff"]
    Implement --> Tests["TA-test-runner runs applicable tests"]
    Tests -->|Coverage selected| Assess["Implementer assesses the named coverage run and assertions"]
    Tests -->|Ordinary selections or no applicable tests| Outcomes{"Required outcomes complete?"}
    Assess --> Outcomes
    Outcomes -->|Passed with no required gaps| FinalChecks["Run Correct English, formatting and Clippy in up to three rounds"]
    FinalChecks --> Result["Return unstaged changes, applicable evidence and remaining findings"]
    Outcomes -->|Required outcome unavailable| Report
    Outcomes -->|Failing case or test protection gap| Limit{"In scope and fewer than two corrective passes used?"}
    Limit -->|Yes| Repair["Correct the defect or tests. Format Rust edits and inspect the diff"]
    Repair -->|Rerun the failed and affected selection| Tests
    Limit -->|No| Report
```

Measure whole packages once for both test outcomes and coverage. Group test
failures and coverage-guided repairs within two corrective passes. After a
rerun, assess the final reports and assertions. Report a test pass separately
from an export failure or missing measurement. Record any findings that remain
after the [final implementation checks](TA-WF-Main-implement-task/SKILL.md#run-final-implementation-checks)
for Verify Master. Required test and coverage evidence still governs whether
the next authorized stage can proceed.

### Commit changes and integrate

[TA-WF-Main-commit-changes](TA-WF-Main-commit-changes/SKILL.md) inspects the
diff, groups and stages only the selected changes, creates commits with English
messages and integrates a task branch into local master. Use a fast-forward
when possible and a merge otherwise. Reconcile selected conflicts within scope.
A scoped commit already on master needs no merge. The main session records
the commits, resulting master SHA, scope, applicable implementation results and
remaining gaps. A separately selected Verify Master checks the integrated files,
including conflict resolutions.

### Verify master

[TA-WF-Main-verify-master](TA-WF-Main-verify-master/SKILL.md) owns the review
rounds below. Tests and reviews use the delivered scope directly on master.
The main session includes applicable pending files and preserves unrelated work.
It records the findings and the decision about each in the affected plans, along
with the exact master commit covered by verification. After a prior publication,
review from the recorded verified and confirmed published commit through the
selected candidate.

Start applicable independent source reviews as inputs and slots become
available. Run the full English operation initially and after each repair.
Commit authorized language edits and repairs, then run the due ordinary tests
and gates. Reconcile the reviews with those outcomes, refreshing affected
source assessments when inputs change. Independently challenge findings and
reported failures from each actual round.

```mermaid
flowchart TD
    Start["Identify the delivered scope on master"] --> Review["Start applicable independent source reviews"]
    Start --> Checks["Complete English and scoped commits.<br/>Run due ordinary tests and gates"]
    Review --> Evidence["Reconcile source review and actual results.<br/>Challenge findings and reported failures"]
    Checks --> Evidence
    Evidence --> Ready{"Required evidence and dispositions current?"}
    Ready -->|Yes| Result["Record the verified master commit"]
    Ready -->|No| CanRepair{"Supported in-scope repair and a pass available?"}
    CanRepair -->|No| Report["Report the issue and leave readiness unverified"]
    CanRepair -->|Yes| Repair["Apply one of up to two corrective passes"]
    Repair --> Impact["Trace affected checks and review.<br/>Retain evidence that still applies"]
    Impact --> Review
    Impact --> Checks
```

Use [Correct English](TA-WF-Step-correct-english/SKILL.md),
[Verify Commit](TA-WF-Step-verify-commit/SKILL.md) for the default verification
profile, [Review Code](TA-WF-Step-review-code/SKILL.md),
[Challenge Findings](TA-WF-Step-challenge-findings/SKILL.md) and
[Commit Changes](TA-WF-Main-commit-changes/SKILL.md) for scoped commits on master.
The default `commit --no-coverage` profile runs ordinary workspace tests, the
standard harness and the Artifact report, Verification CLI and Workflow capture
contracts, alongside the required gates and engine FPS cases.
Select the [milestone profile](../../tools/verify/README.md#completion-verification)
here only when requested. It runs seven other Python suites after the full
SingleStepTests.

### Close task

[TA-WF-Main-close-task](TA-WF-Main-close-task/SKILL.md) uses a specific verified
master commit that includes the selected tasks and their corrections. It
verifies that the archive holds the required outputs and final plan before
removing their sources.
The diagram shows the steps for closing a task locally.

When the engineer asks to close and publish the task, the main session also
uses the [publication procedure](TA-WF-Main-close-task/references/local-integration.md#publish-the-selected-verified-commit)
to check all outgoing commits against the actual destination, publish the fixed
verified SHA and confirm the remote result before cleanup. The final
archived plan retains the confirmation for the next review. Later local tasks
and a plan-removal commit can remain ahead of publication.

```mermaid
flowchart TD
    Evidence["Confirm current final master evidence and<br/>integration"]
    Evidence --> Preserve["Preserve reports, outputs and needed plan/context"]
    Preserve --> Copy["TA-WF-Step-collect-task-records copies outputs<br/>from the task checkout and selected paths on master"]
    Copy --> Plan["Archive the final plan"]
    Plan --> Verified{"Are the required outputs and<br/>final plan copies verified?"}
    Verified -->|Yes| Remove["Remove eligible task resources and<br/>completed plan copies"]
    Verified -->|No| Retain["Keep affected sources and successful copies.<br/>Report the failed operation"]
    Retain -->|Independent cleanup prerequisites met| Remove
    Retain -->|No independent cleanup can proceed| Result
    Remove --> Graph["TA-Graphify-refresh for project on final local<br/>master"]
    Graph --> Result["Return archive, cleanup outcomes and graph freshness<br/>limits"]
```

Use [collect-task-records](TA-WF-Step-collect-task-records/SKILL.md) to preserve
records and [Graphify-refresh](TA-Graphify-refresh/SKILL.md) to refresh the graph
after cleanup.
The [artifact tool](../../tools/artifacts/README.md), `tools/worktree.ps1` and
ordinary Git and file operations preserve and remove the selected resources.
For a selected tracked plan, commit only its removal as housekeeping. Close
the task only when the required evidence is present and still applies.
After a partial failure, continue independent authorized steps whose
prerequisites are met. Report the completed steps so the next attempt picks
up the remaining work.
Report the actual local graph source and how current its document semantics are.
The graph can cover later local files and commits beyond the published cutoff.

### Close milestone

[TA-WF-Main-close-milestone](TA-WF-Main-close-milestone/SKILL.md) verifies and removes
the selected completed roadmap item. The item can include work from several tasks,
each with its own task closure.

```mermaid
flowchart TD
    Scope["Select exact completed roadmap scope"] --> Scan["Scan every workspace package for candidate<br/>unused public functions"]
    Scan --> ScanPassed{"Workspace scan passed?"}
    ScanPassed -->|No| Keep["Keep roadmap and diary in place<br/>and report the findings or failure"]
    ScanPassed -->|Yes| Tests["Run full SingleStepTests, Python suites and<br/>remaining milestone checks"]
    Tests --> Passed{"Milestone profile passed?"}
    Passed -->|No| Keep
    Passed -->|Yes| Remove["Remove verified completed scope<br/>and check the roadmap and affected references"]
    Remove --> Diary["TA-WF-Step-compact-diary for settled milestone<br/>history"]
    Diary --> Words["TA-WF-Step-report-word-usage: rank words and assess their use<br/>in the final documentation"]
    Words --> Result["Return removed scope, retained work, actual checks<br/>and word-usage findings"]
```

The main session assigns [Compact Diary](TA-WF-Step-compact-diary/SKILL.md)
to `TA-doc-updater` and runs [Report Word Usage](TA-WF-Step-report-word-usage/SKILL.md).
The word report includes 20 ranked
candidates, an assessment of their use and suggested vocabulary exclusions. It
does not edit text or set a word-frequency pass/fail threshold. This operation
runs the full milestone profile. After a failure, the engineer directs any
repairs and commits, and a fresh milestone run must pass all required checks before
the roadmap edit proceeds. The operation ends with the word-usage report.

## What review-code includes

[TA-WF-Step-review-code](TA-WF-Step-review-code/SKILL.md) coordinates independent
assessments chosen from the actual change.

```mermaid
flowchart TD
    Review["TA-WF-Step-review-code"] --> Behavior["TA-WF-Step-review-behavior"]
    Review --> Architecture["TA-WF-Step-review-architecture"]
    Review --> Tests["TA-WF-Step-review-tests<br/>Scenarios, assertions and actual test evidence"]
    Review --> Docs["TA-WF-Step-review-docs"]
```

| Component | Scope when selected |
| --- | --- |
| [review-behavior](TA-WF-Step-review-behavior/SKILL.md) | Behavior, specification compliance and affected interactions; selected stage-wide review includes unchanged affected code and the full static semantic check |
| [review-architecture](TA-WF-Step-review-architecture/SKILL.md) | Architecture, authoritative definitions, ownership and complete internal migrations |
| [review-tests](TA-WF-Step-review-tests/SKILL.md) | Scenarios, fixtures, assertions, test outcomes, gates and evidence freshness. Code/test changes receive a separate reviewer instance. |
| [review-docs](TA-WF-Step-review-docs/SKILL.md) | Affected Design documents, requirements, instruction ownership and retained knowledge. If the assignment includes Design documentation, follow Review Docs for the full Design link and metadata audit command and its required evidence. |

Select review assignments based on what the delivery affects. After either
[Verify Master](TA-WF-Main-verify-master/SKILL.md) repair, rerun affected tests
and gates, refresh affected reviews and keep applicable evidence. Ask the tests
reviewer to reassess when a repair changes what a test protects. Checks alone
suffice when all independent assessments still apply. A verdict alone gives no
authority to start another round.

The test runner collects implementation coverage and the implementer checks it
against required behavior and assertions. The master tests reviewer uses source,
ordinary outcomes and gates.

## Other selected operations

These capabilities support an assigned task or run as selected standalone work:

| Need | Entry point |
| --- | --- |
| Register a selected thread and verify the archive file | [TA-WF-Step-register-execution](TA-WF-Step-register-execution/SKILL.md) |
| Provision a selected task worktree | [TA-WF-Step-start-plan](TA-WF-Step-start-plan/SKILL.md) |
| Design tests for agreed requirements | [TA-WF-Step-design-tests](TA-WF-Step-design-tests/SKILL.md) |
| Assess, author or restructure documentation | [TA-WF-Step-update-docs](TA-WF-Step-update-docs/SKILL.md) |
| Capture environment inventory in an existing execution archive | [TA-WF-Step-capture-environment](TA-WF-Step-capture-environment/SKILL.md) |
| Research manuals, physical measurements or reference models | [TA-Hardware-research](TA-Hardware-research/SKILL.md) |
| Investigate emulation costs and optimization candidates | [TA-profile-emulation](TA-profile-emulation/SKILL.md) |
| Navigate an explicitly selected existing graph | [TA-Graphify-query](TA-Graphify-query/SKILL.md), [explain-symbol](TA-Graphify-explain-symbol/SKILL.md), [find-path](TA-Graphify-find-path/SKILL.md) |
| Refresh graph structure or extract selected document semantics | [TA-Graphify-refresh](TA-Graphify-refresh/SKILL.md), [extract-semantics](TA-Graphify-extract-semantics/SKILL.md) |
| Index explicitly accepted Amiga documentation | [TA-RAG-index-amiga](TA-RAG-index-amiga/SKILL.md) |
| Capture an existing supported GUI scenario | [TA-capture-gui-screenshot](TA-capture-gui-screenshot/SKILL.md) |
| Implement selected PowerShell tooling | [TA-write-powershell](TA-write-powershell/SKILL.md) |

The [knowledge tools guide](../references/knowledge-tools.md) explains when graph
navigation, RAG retrieval, hardware research or screenshots help an assignment.
Discovery does not itself select indexing or graph refresh. `TA-Graphify-`,
`TA-RAG-` and `TA-Hardware-` group specialist skills by domain; these names identify
skills, not agent roles.

## Results and tool references

Under the [result contract](../references/workflow-contract.md#inputs-and-outputs),
agents send a written account and JSON that follows the [handoff schema](../../.agents/references/result.schema.json)
to the main session. The engineer receives a plain-language summary of the
outcome, relevant checks and unfinished work, with an optional link to an
existing saved result.

Use [verification commands](../../tools/verify/README.md) for actual tests,
quality checks and coverage; full milestone tests are also available without
closing a roadmap item. The verifier reports executed checks and does not publish
Git changes or reuse a previous passing verdict. See the
[capture guide](../../tools/telemetry/README.md) for telemetry and execution
archives and the [artifact guide](../../tools/artifacts/README.md) for preserving
local outputs before cleanup. Native test reports normally already live in the
primary checkout's ignored `.agent/task-archives/` directory.

# Task workflow and skills

This guide shows how to implement an approved plan, verify the result and close
the task. Each linked `SKILL.md` explains what the skill needs, what it does and where
it stops. [AGENTS.md](../../AGENTS.md) defines authorization and assignment
rules. The [agent role guide](../../.codex/agents/README.md) explains who
performs each kind of work.

The engineer can select one operation or authorize a sequence in ordinary
language. The session uses the skill descriptions and how the engineer
requested the operation to choose the skills that carry it out. When the engineer
authorizes a sequence, follow the order shown by the arrows. Each operation reports what happened.
Stop dependent work if a required check fails or a required result or record
is missing.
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
    Plan --> Ready["Plan with agreed scenarios and acceptance criteria"]
    Ready --> Execute["Engineer requests execution of the approved plan"]
    Existing["Previously approved plan"] --> Execute
    Execute --> Implement["TA-WF-Main-implement-task"]
    Implement --> Result["Unstaged changes, test outcomes and coverage assessment when required"]
    Result -->|Delivery authorized and required implementation checks and assessments complete| Commit["TA-WF-Main-commit-changes"]
    Commit --> Integrated["Selected changes on local master with the resulting SHA and test and coverage results that still apply"]
    Integrated -->|Final verification authorized| Verify["TA-WF-Main-verify-master"]
    Verify --> Passed{"Do the required checks and reviews establish readiness?"}
    Passed -->|Yes, the engineer asked to close the task| Close["TA-WF-Main-close-task"]
    Passed -->|Required issue remains| Decision["Report the issue and retain task resources"]
```

## Main operations and their component skills

Component skills can also be selected independently.

### Plan change

[TA-WF-Main-plan-change](TA-WF-Main-plan-change/SKILL.md) assigns one planner
to create or amend the plan. The planner puts the agreed change, acceptance
criteria, scenarios and expected outcomes in one draft or one requested plan
file. The plan describes component responsibilities and constraints. The
implementer chooses routine code details within them. On amendment, the planner
reconciles affected scenarios and retains the IDs of scenarios still in scope.
For a saved plan, the main session ends the operation with one wording pass by
`TA-doc-updater` on the plan and its scenarios together. The main session keeps
[task status](../references/workflow-contract.md#task-status-in-the-primary-plan)
in the primary plan, including when work resumes or a status question changes
its conclusion.

### Implement task

[TA-WF-Main-implement-task](TA-WF-Main-implement-task/SKILL.md) resolves the
approved plan and destination and verifies the registration file in the primary
checkout. For a production change, the implementer changes the production
code and checks compilation before the planner designs the affected tests.
The planner records the design in the same primary plan. The implementer
then updates or writes the tests. The runner executes the assigned selection
and returns test outcomes and any same-run coverage reports for the implementer
to assess.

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
    Assign --> Production{"Does the plan change production code?"}
    Production -->|Yes| Code["Implement and check affected production targets"]
    Code -->|Compilation passed| Design["TA-planner reviews assertions and records test design in the primary plan"]
    Code -->|Required compilation check failed| Report
    Production -->|No| Other["Use applicable test design or make documentation edits"]
    Design --> Edits["Implement test design, format Rust edits and inspect the diff"]
    Other -->|Tests in scope| Edits
    Other -->|Documentation only| Outcomes
    Edits --> Tests["TA-test-runner runs tests selected from the approved plan"]
    Tests -->|Coverage selected| Assess["Implementer assesses the named coverage run and assertions"]
    Tests -->|Ordinary tests or no tests required| Outcomes{"Required outcomes complete?"}
    Assess --> Outcomes
    Outcomes -->|Passed with no required gaps| FinalChecks["Run Correct English, formatting and Clippy in up to three rounds"]
    FinalChecks --> Result["Return unstaged changes, results of selected tests and checks,<br/>coverage assessment and remaining findings"]
    Outcomes -->|Required outcome unavailable| Report
    Outcomes -->|Failing case or test protection gap| Limit{"In scope and fewer than two corrective passes used?"}
    Limit -->|Yes| Repair["Correct the defect or tests. Recheck production changes and reconcile affected test design"]
    Repair -->|Rerun the failed and affected selection| Tests
    Limit -->|No| Report
```

Measure whole packages once for both test outcomes and coverage. Group test
failures and coverage-guided repairs within two corrective passes. After a
rerun, assess the final reports and assertions. Record whether tests passed
and whether coverage export produced a usable report for the returned inputs.
The next authorized stage depends on passing the selected tests, completed
required coverage assessments and the results of the
[final implementation checks](TA-WF-Main-implement-task/SKILL.md#run-final-implementation-checks).
If any required result is missing or fails, record which step it blocks.

### Commit changes and integrate

[TA-WF-Main-commit-changes](TA-WF-Main-commit-changes/SKILL.md) inspects the
diff, groups and stages only the selected changes, and creates commits with
English messages. In the primary checkout on `master`, the main session checks
whether local `master` already includes the task branch, can advance directly
to its tip or needs a merge commit. It resolves selected conflicts within scope
and records the outcome and resulting master SHA. It reports which
implementation results still apply to the integrated files and which checks
remain due. A separately selected Verify Master checks the delivered changes,
including conflict resolutions.

### Verify master

[TA-WF-Main-verify-master](TA-WF-Main-verify-master/SKILL.md) owns the review
rounds below. Tests and reviews use the delivered scope directly on master.
The main session accounts for uncommitted changes in files the checks and
reviews read and preserves unrelated work.
It records findings and decisions in the affected plans along with the exact
master commit, selected checks, report paths and any remaining blockers.
After a previous push, use the last verified SHA recorded as the confirmed
remote `master` tip as the review base if it is in the selected commit's history.
The review base sets the changes to assess. Run checks at the scope prescribed
by the selected verification.

Start each required source review as soon as the session can launch a fresh,
independent reviewer and give them the sources they need. Run the full
English operation initially and after each repair.
Commit authorized language edits and repairs, then run the required ordinary
tests and gates. A passing result applies to the selected commit when its
scope covers the change and differences from the original inputs cannot affect
the result. Rerun affected checks and refresh affected reviews. Independently
challenge findings and reported failures from each actual round.

```mermaid
flowchart TD
    Start["Identify the delivered scope on master"] --> Review["Start the independent source reviews the change requires"]
    Start --> Checks["Complete English and scoped commits.<br/>Run due ordinary tests and gates"]
    Review --> CheckResults["Reconcile source review and actual results.<br/>Challenge findings and reported failures"]
    Checks --> CheckResults
    CheckResults --> Ready{"Do the required check and review results and decisions still apply?"}
    Ready -->|Yes| Performance["Finish the performance phase when required"]
    Performance -->|Passed or outside selection| Result["Record the verified master commit"]
    Performance -->|Failed or pending| Report
    Ready -->|No| CanRepair{"Supported in-scope repair and a pass available?"}
    CanRepair -->|No| Report["Name the failed check, missing result or finding that blocks readiness"]
    CanRepair -->|Yes| Repair["Apply one of up to two corrective passes"]
    Repair --> Impact["Trace affected checks and review.<br/>Keep results and reports that still apply"]
    Impact --> Review
    Impact --> Checks
```

Use [Correct English](TA-WF-Step-correct-english/SKILL.md),
[Verify Commit](TA-WF-Step-verify-commit/SKILL.md) for the default verification
profile, [Review Code](TA-WF-Step-review-code/SKILL.md),
[Challenge Findings](TA-WF-Step-challenge-findings/SKILL.md) and
[Commit Changes](TA-WF-Main-commit-changes/SKILL.md) for scoped commits on master.
The ordinary portion of `commit --no-coverage` runs the workspace tests, the
standard harness, the Artifact report, Verification CLI and Workflow capture
contracts, and the required gates. Finish the serial FPS and component batch
after all agreed reviews, repairs and checks. When the engineer also selects
the [milestone profile](../../tools/verify/README.md#completion-verification),
finish its checks before timing. Select the full CPU vectors explicitly.

### Close task

[TA-WF-Main-close-task](TA-WF-Main-close-task/SKILL.md) uses a specific verified
master commit that includes the selected tasks and their corrections. It
verifies that the archive holds the required outputs and final plan before
removing their sources.
The diagram shows the steps for closing a task locally.

When the engineer asks to close and publish the task, the main session checks
the commits it would send and confirms the selected verified SHA at the
destination `refs/heads/master` before removing selected task resources. The archived plan keeps the
confirmation for the next review. Later local tasks and a plan-removal commit
can remain on local `master` beyond that SHA. Follow the
[procedure for pushing the selected commit](TA-WF-Main-close-task/references/local-integration.md#publish-the-selected-verified-commit).

```mermaid
flowchart TD
    ConfirmCommit["Confirm that required checks and reviews apply to the verified master commit<br/>and that the commit includes the selected work"]
    ConfirmCommit --> Preserve["Preserve reports, outputs and needed plan/context"]
    Preserve --> Copy["TA-WF-Step-collect-task-records copies outputs<br/>from the task checkout and selected paths on master"]
    Copy --> Plan["Archive the final plan"]
    Plan --> Verified{"Are the required outputs and<br/>final plan copies verified?"}
    Verified -->|Yes| Remove["Remove branches, worktrees and completed plan copies<br/>that pass the ownership and Git checks"]
    Verified -->|No| Retain["Keep affected sources and successful copies.<br/>Report the failed operation"]
    Retain -->|Other items meet the removal conditions| Remove
    Retain -->|No other items can be removed| Result
    Remove --> Graph["TA-Graphify-refresh for project on final local<br/>master"]
    Graph --> Result["Report archive paths, what happened to each selected<br/>resource and any limit on graph freshness"]
```

Use [collect-task-records](TA-WF-Step-collect-task-records/SKILL.md) to preserve
records and [Graphify-refresh](TA-Graphify-refresh/SKILL.md) to refresh the graph
after the selected branch, worktree and plan removal steps.
The [artifact tool](../../tools/artifacts/README.md), `tools/worktree/worktree.ps1` and
ordinary Git and file operations preserve and remove the selected resources.
For a selected tracked plan, commit only its removal as housekeeping. Close
the task only when the records of the required checks and reviews establish
readiness for the verified master commit.
After a partial failure, continue independent authorized steps when they have
the records they need. Record what succeeded, what blocked the remaining
steps and which archive or plan to use on retry. For the project graph, report
which checkout, commit and working files it used. Its inputs can include local
work beyond the task's verified master commit or the SHA confirmed at the remote.

### Close milestone

[TA-WF-Main-close-milestone](TA-WF-Main-close-milestone/SKILL.md) verifies and removes
the selected completed roadmap item. The item can include work from several tasks.
The engineer can ask to close each task separately.

```mermaid
flowchart TD
    Scope["Select exact completed roadmap scope"] --> Scan["Scan every workspace package for candidate<br/>unused public functions"]
    Scan --> ScanPassed{"Workspace scan passed?"}
    ScanPassed -->|No| Keep["Keep roadmap and diary in place<br/>and report the findings or failure"]
    ScanPassed -->|Yes| Tests["Run the Python suites, applicable native cases<br/>and browser integration"]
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
    Review --> Tests["TA-WF-Step-review-tests<br/>Scenarios, assertions and actual test results"]
    Review --> Docs["TA-WF-Step-review-docs"]
```

| Component | Scope when selected |
| --- | --- |
| [review-behavior](TA-WF-Step-review-behavior/SKILL.md) | Behavior, specification compliance and affected interactions; selected stage-wide review includes unchanged affected code and the full static semantic check |
| [review-architecture](TA-WF-Step-review-architecture/SKILL.md) | Architecture, authoritative definitions, ownership and complete internal migrations |
| [review-tests](TA-WF-Step-review-tests/SKILL.md) | Scenarios, fixtures, assertions, test outcomes, gates and whether the results still apply. Code/test changes receive a separate reviewer instance. |
| [review-docs](TA-WF-Step-review-docs/SKILL.md) | Affected Design documents, requirements, instruction ownership and retained knowledge. If the assignment includes Design documentation, follow Review Docs for the full recursive audit command for Design links and metadata and what to report. |

Select review assignments based on what the delivery affects. After either
[Verify Master](TA-WF-Main-verify-master/SKILL.md) repair, rerun affected tests
and gates and refresh affected reviews. Ask the tests reviewer to reassess
when a repair changes what a test protects. Retain the original results and
record why their scope and inputs still cover any unchanged conclusions.
Checks alone suffice when all independent assessments still apply. A further
round needs an issue to address within the remaining authorized scope.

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
| Refresh the selected code graph | [TA-Graphify-refresh](TA-Graphify-refresh/SKILL.md) |
| Index explicitly accepted Amiga documentation | [TA-RAG-index-amiga](TA-RAG-index-amiga/SKILL.md) |
| Preview Mermaid diagrams from Markdown or raw source | [ta-render-mermaid](ta-render-mermaid/SKILL.md) |
| Capture an existing supported GUI scenario | [TA-capture-gui-screenshot](TA-capture-gui-screenshot/SKILL.md) |
| Implement selected PowerShell tooling | [TA-write-powershell](TA-write-powershell/SKILL.md) |

The [knowledge tools guide](../references/knowledge-tools.md) explains when graph
navigation, RAG retrieval, hardware research, Mermaid previews or screenshots
help an assignment.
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
local outputs before removing the worktree or plan copies that hold them.
Native test reports normally already live in the
primary checkout's ignored `.agent/task-archives/` directory.

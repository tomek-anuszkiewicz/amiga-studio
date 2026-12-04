# Agent roles

The engineer selects the work. The main session coordinates it and assigns a
specialist to each operation that calls for one. The role TOML files in this
directory give specialists their role instructions. The
[workflow guide](../../.agents/skills/README.md) links to the skills, which
explain what each specialist does, what inputs to use and when to stop.

[AGENTS.md](../../AGENTS.md#subagent-assignment-and-model-selection) governs
delegation and the choice of model and reasoning effort.

## Roles and responsibilities

| Role | Purpose |
| --- | --- |
| [TA-planner](TA-planner.toml) | Create or amend a change plan and its test design together. The implementer writes executable tests. |
| [TA-implementer](TA-implementer.toml) | Implement assigned code, tests and necessary documentation, and assess implementation coverage |
| [TA-code-reviewer](TA-code-reviewer.toml) | Independently assess behavior, architecture or tests in a fresh context. A fresh instance challenges reported findings. |
| [TA-doc-reviewer](TA-doc-reviewer.toml) | Independently review selected documentation for clarity, accuracy and missing information |
| [TA-doc-updater](TA-doc-updater.toml) | Revise selected documentation, edit saved plans and test designs for clarity, and consolidate assigned diary history |
| [TA-test-runner](TA-test-runner.toml) | Run selected tests, checkers and coverage measurements and report actual logs and outcomes. Repairs require a separate assignment. |
| [TA-hardware-researcher](TA-hardware-researcher.toml) | Investigate selected hardware sources while distinguishing manuals, physical measurements and reference-model behavior |

One planner creates or amends the change plan and test design in the same
assignment.
The implementer turns approved scenarios into executable tests. The test runner
collects the selected outcomes and measurements. During implementation, the
implementer checks coverage and assertions against changed behavior. On master,
the tests reviewer starts with scenarios, fixtures and assertions. When test
and checker results arrive, the reviewer checks which tests and checkers ran
and whether the candidate changes any inputs that can affect those results.
Name the required runs that are missing or need to be repeated.
An assignment to correct a finding can add tests for already approved behavior.
Get the engineer's approval before adding new behavior or expanding the agreed
scope.

Each review starts in a fresh, independent context. The tests reviewer runs
in an instance separate from the author and the behavior and architecture
reviewers. The runtime can run multiple instances of one role independently
or in parallel, up to its limit on concurrent agents. Parallel test commands need
separate writable outputs. Serialize coverage runs that share a writable build
target. The [workflow guide](../../.agents/skills/README.md) shows where each assignment
fits, including the review rounds.

## Model and reasoning selection

Before each launch, the main session reads the assignment and selects the
subagent's model and reasoning effort. It makes this selection again for
corrective work. Follow the [root policy](../../AGENTS.md#subagent-assignment-and-model-selection)
for precedence, defaults and changes to hardware behavior.

The [project configuration](../config.toml) supplies fallback defaults. The role
files leave model settings unset so the choices for the assignment can take effect.

When the coordinator identifies a chipset timing change in an implementation
assignment, it selects the model and reasoning effort required by the hardware
rule. It makes a fresh selection for a later repair and selects settings
separately for reviewers and command runners. The main session uses its
current model throughout the main workflow, including when it loads a skill.

Before each launch, the coordinator announces the role, model, reasoning effort
and reason for the selection. It gives the subagent the selected skill, checkout,
requirements, plan and findings, scope of permitted edits and expected result.
The role instructions and assignment describe the work. Sandbox restrictions
come from the runtime. Check what the runtime records about the launch to
confirm that an independent agent started and used the selected model.

The coordinator interprets each agent's assignment to determine which policy
rules apply. The runtime may need a new session to load new role or
configuration metadata. Confirm the effective settings from the runtime's
records when it provides them. State when a launch failed or the runtime
records leave the result unconfirmed. If a role or setting is unavailable,
report which assignment could not launch as specified and leave the work for
the selected role and settings.

## Results

Under the [result contract](../../.agents/references/workflow-contract.md),
specialists send an explanation and JSON to the main session, which reports to
the engineer in plain language. A completed assessment can leave findings open.
The engineer can authorize a repair, another operation or a sequence of
assignments.

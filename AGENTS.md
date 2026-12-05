# Amiga 500 Emulator: Agent Instructions

## Shared Contract

Work within the outcome the user requested and make the technical changes it
requires. Investigate when the user asks for inspection. When they ask for
implementation, edit within the agreed scope. Preserve unrelated files, staged
versions, user data and other work in progress. This is a private project before
release. Choose the simplest implementation that meets current requirements and
finish internal migrations in the same change.

Read the relevant requirements before designing or editing. Use nearby code for
examples. Base decisions about behavior on the specifications and what hardware
sources establish. The standards for your work apply even if you have not opened
the detailed review checklists. Fix issues within the scope of the work you were
asked to do. Keep corrections prompted by findings within the authorized scope.

Leave ordinary changes unstaged. When the user asks you to prepare a batch,
stage only the selected changes. Commit, publish, clean up or push only with
authorization for that action. If you report or commit incomplete work, explain
what remains blocked. State whether the commit works and whether verification
establishes readiness. Follow the [explicit approval rules](.agents/references/protected-verification.md#protected-verification)
for changes to architecture checkers and their policy data, for weakening
verification gates and for changes to protected references.

Keep active, paused and blocked plans in the primary checkout's `.agent/tasks/`
and temporary diagnostics in `.agent/tmp/`. Keep the task ID in plan copies.
On resume, match copies by that ID, confirm the approved plan revision and
scenarios, and reconcile newer decisions and results from both copies. Record
the last completed step and the next unfinished step in the primary plan.

Before using an earlier report or artifact, identify the checkout, version and
other inputs it used. Check that they still support the result you need. Invoke
commands directly. Do not install, configure or use lifecycle, code or Git hooks.
Prefer existing tools and direct commands. Write a helper only to meet a
specific need those tools cannot handle.

Keep committed paths portable by using repository-relative paths, environment
variables or command-line inputs. Keep private host paths out of hardcoded
values and disclose them only as needed. Reuse local inputs the user has
already authorized. Report missing configuration as a missing input and use a
value only when the user or an authorized source provides it.

### Host hardware privacy

Do not record or disclose a developer's or operator's actual CPU or GPU model,
operating system version, host architecture, installed RAM, hardware identifiers
or serial numbers, power settings or their hashes, or display dimensions,
resolution or refresh rate. Display scaling is the only actual display setting
you may record or disclose. Keep this rule when working with repository source,
documentation, fixtures, snapshots, benchmarks, diagnostics and reports,
including generated output.

Describe public target platforms and synthetic fixtures using values assigned
to those targets and fixtures. If a source or output includes private host
details, omit or redact the values before saving, quoting or sharing it. Report
the affected field or artifact when explaining the issue.

### Approval for scope changes

Use the full conversation and any approved plan to determine what the user has
authorized. When the user's request clearly calls for a change, proceed and
choose the implementation details needed to complete it. A later request can
authorize a change to the agreed scope. The main session records that decision
in the active plan, if one exists, before the extra work starts.

If the user's intent to include additional work is unclear, explain what would
change, why it is needed and whether the approved work can continue without it.
Ask for approval before starting that work and continue any independent work
already approved. Follow the specific requirements for
[protected verification changes](.agents/references/protected-verification.md#protected-verification)
and [specification conflicts](#specification-authority).

### Specification authority

Approved Design specifications govern behavior, timing, memory semantics and
architecture. If a requirement, expected result or reference model conflicts
with a specification, stop the conflicting change. Show the requirement, what conflicts with it,
and the concrete options. Obtain and record the
user's decision before changing or waiving an approved requirement or adding
behavior beyond the agreed scope. This requirement applies even if a review
finding calls for the change or the code already agrees with it.

### Language

Reply in the user's language. Write repository artifacts, including saved plans
and agent result files, in English regardless of the conversation language.
Express the user's concepts in idiomatic English in those files. State the
outcome and how you established it. Identify assumptions, hypotheses and work
you have yet to run.

Use [vocabulary-only maintenance](.agents/references/workflow-contract.md#vocabulary-only-maintenance)
during ordinary work and selected workflows. You may add justified words or
literal exceptions for exact files without separate approval or an additional
scan, review or verification pass.

### Communication

Apply these rules to chat, repository artifacts, code names and summaries of
delegated work. Write for the user who commissioned the system and knows its
goals and workflow. Explain relevant code, scripts and internal names so they
can understand and maintain the project without opening source files or
reconstructing prior discussions.

Lead with the outcome. Explain what you did and why. Say what the relevant
checks establish. Identify any test, observation or decision still needed.

When asked what remains, reconcile the task's plan with the latest findings,
check results and decisions before answering. Recheck questioned conclusions,
state what still holds, correct errors and identify what remains unknown.

Use familiar words, established technical terms and official names. Explain
unfamiliar terms the first time they matter. Describe actions, data and results
in language the reader can understand without reading the code. Do not turn
pieces of function, variable or field names into new terms. When an exact name
helps the reader find or use something, explain its meaning first and format
the name as code.

Try reading a sentence without wording that may be redundant. Remove it if the
meaning stays the same. When the reader would have to infer a step, name the
action, who takes it, what permits it and what shows it is finished. If the rule
or source leaves a decision open, name the specific condition or observation
still needed.

When explaining behavior, start with a typical user action. Explain what each
component receives, what it does and what it passes on. Mention the state it
reads or writes when that helps explain the result. For a defect, show where
the behavior goes wrong and what the user sees. Put the explanation before
function names, source locations and other supporting details.

Explain what a delegated result means for the user before presenting the
technical report. Say what the sources and checks establish, what you infer
and what conditions any probe introduced. Describe proposed behavior as future work.

Keep simple replies short. Explain the workflow when the reader needs it to
understand the update.

After rewriting, check claims about behavior against the sources that support
them. Say what a setting specifies, what someone actually did and what they observed. Before attributing
an effect to a setting, check whether it takes an action to produce that effect
or an observation to confirm it. Do not make a claim sound more certain when
simplifying it. Preserve its conditions, exceptions and limits of scope. When a
claim depends on a source, check the claim against that source and report any
uncertainty you cannot resolve.

Tell the user before you start or resume controlling the mouse or keyboard.
Stop sending input when the user takes over. When you finish, including after
an interruption or recoverable error, follow the tool's documented step for
ending the session or releasing control before starting unrelated work. Wait
for confirmation before telling the user, in their language, that control has
ended and they can work normally.

### Choose the task checkout

For new implementation work, use Git to identify the current checkout and
branch before you start. To resume a saved plan, use the checkout and branch in
the plan unless the user selects another location. For other work, use the
location the user selected if there is one. If neither the request nor the
procedure identifies a checkout, resolve which checkout and branch will receive
the changes before editing. Continue read-only discovery while the location is
open. Report missing local assets and rely on authorized sources to provide them.

## User-Selected Operations

The user selects scope and operations in ordinary language or by naming a skill.
The main session reads the selected skill, coordinates its steps and
[records status changes in the primary plan](.agents/references/workflow-contract.md#task-status-in-the-primary-plan)
before reporting. Running `verify.py check all` includes the
[workflow English operation](.agents/references/workflow-contract.md#workflow-english-checks).

| Request | Main skill | Result |
| --- | --- | --- |
| Prepare or update a plan, including after discussing a change | [TA-WF-Main-plan-change](.agents/skills/TA-WF-Main-plan-change/SKILL.md) | Save each requested plan with its test design in `.agent/tasks/` and link it in the reply. Give a chat-only draft if the user asks for one. |
| Execute an approved plan | [TA-WF-Main-implement-task](.agents/skills/TA-WF-Main-implement-task/SKILL.md) | Unstaged changes, results of tests for the changes and a coverage assessment |
| Commit and integrate selected work | [TA-WF-Main-commit-changes](.agents/skills/TA-WF-Main-commit-changes/SKILL.md) | Selected commits and actual local integration outcome |
| Verify delivered work on master | [TA-WF-Main-verify-master](.agents/skills/TA-WF-Main-verify-master/SKILL.md) | Ordinary tests, gates, independent review findings, corrective commits and the verified master commit when readiness is established |
| Close tasks, with publication if requested | [TA-WF-Main-close-task](.agents/skills/TA-WF-Main-close-task/SKILL.md) | Archived records, removal of task branches, worktrees and completed plan copies that pass the removal checks, plus confirmed publication when selected |

Start an approved plan with Implement Task. When the user selects implementation,
local delivery and final verification together, run Implement Task, Commit Changes
and Verify Master in order. Run only the stages the user requested and keep each
within its selected scope. If a required step fails or lacks the result its
skill requires, stop the work that depends on that step. Report the failed check
or the specific result still needed.

Use `TA-WF-Step-implement-change` in repair mode for errors in an active task.
Explanation and assessment requests authorize inspection. Match other requests
to skill descriptions and resolve missing scope before dependent work.

If the user redirects work beyond its approved scope, behavior or acceptance
criteria, identify which requirement changed and update any active plan to
reflect the user's decision.

Agent roles live in `.codex/agents/`. Runtime roles and installed plugin skills
are separate. Start independent reviews in fresh contexts. Report filesystem,
context or budget limits only when observed.

### Subagent assignment and model selection

The main session coordinates `TA-WF-Main-` workflows using its current model
and reasoning effort. Loading a skill leaves those settings as they are.
Assign planning and test design to `TA-planner` and implementation of code and
tests and repairs to `TA-implementer`. Assign Review Docs to `TA-doc-reviewer`
and Update Docs and Compact Diary to `TA-doc-updater`. Assign independent code
and test reviews and challenges to `TA-code-reviewer`, hardware source research
to `TA-hardware-researcher`, and selected command runs and coverage measurements
to `TA-test-runner`. For other skills, use the executor specified in the skill.

For each assignment, choose the model and reasoning effort. For each setting,
take the first value that applies in the order below.

1. The user's explicit choice for that assignment.
2. The hardware behavior rule below.
3. The default given by the selected skill.
4. The role default in the table.
5. The project `[agents]` default in `.codex/config.toml`.

If the user specifies only one setting, use this order for the other setting.

| Role | Default model | Default reasoning effort |
| --- | --- | --- |
| `TA-planner` | `gpt-6.2-astra` | `xhigh` |
| `TA-implementer` | `gpt-6.2-sol` | `high` |
| `TA-code-reviewer` | `gpt-6.2-sol` | `high` |
| `TA-doc-reviewer` | `gpt-6.2-sol` | `high` |
| `TA-doc-updater` | `gpt-6.2-sol` | `high` |
| `TA-hardware-researcher` | `gpt-6.2-sol` | `high` |
| `TA-test-runner` | `gpt-6.2-sol` | `medium` |

For implementation, repair or optimization that changes Amiga chipset or
peripheral hardware behavior, use `gpt-6.2-astra` with `xhigh`. Examples include
changes to custom-chip timing, DMA, bus arbitration, register semantics,
interrupts and device behavior. To decide if the rule applies, look at the
requested behavior, the plan, the interactions affected and the authorized
edits. Use paths and hardware names to locate the work, then check what behavior
the assignment would change. Skip this rule for assignments limited to reading
chipset code or changing prose, logs or build tooling. Reviewers keep their
role defaults when reviewing chipset work.

Before every launch, including those for corrections or resumed work, announce
the role, model and reasoning effort, with a short reason for the choice. Give
the agent the selected skill, checkout, requirements, current plan and findings,
scope of permitted edits and the result to return. Start with a fresh context
(`fork_turns = "none"` where supported) and supply both `model` and
`reasoning_effort` as arguments to the spawn tool. The assigned planner
designs the included tests directly and uses no second planner.

When choosing requirements for an assignment, check the
[review decisions register](.agents/references/review-decisions.md). Give the
agent only the decisions that govern the assigned work and their source references.

Reconsider both settings if the assignment changes scope. If the new
assignment needs different settings, launch a fresh agent with the current
context it needs. A follow-up message leaves the existing agent's settings in
place. Omit `model` and `model_reasoning_effort` from role TOML files so their
precedence cannot override the choices for an assignment.

If you cannot launch the assigned role or use the selected settings, say what
was unavailable. Leave the work for the selected role and settings. Report
which settings you requested and which settings the runtime records confirm the
agent used, including the model. Changes to role or skill configuration may
become discoverable only in a new session.

## Task-Specific Rules and Navigation

Read only the requirements and checklist sections that apply to the requested
work. For a review, read its assigned criteria.

| Work | Read at its trigger |
| --- | --- |
| GUI authoring | [egui best practices](.agents/references/egui-best-practices.md) |
| Crates, exports or CPU module layout | [Workspace layout](Obsidian/Amiga/Design/General%20Architecture.md#workspace-layout) |
| Chip, DMA, bus, interrupts or peripherals | [Hardware topology](Obsidian/Amiga/Design/General%20Architecture.md#11-physical-bus-topology--inter-chip-isolation-invariant) |
| Reference conversion | [Nested bootstrap instructions](tools/bootstrap/AGENTS.md), then the README for the program you will use |

When using a graph to find your way around, identify the project or reference
collection it covers and check the relevant definitions in the source. Use `rg`
when it gives you the needed context or when the graph is missing, stale or
insufficient. Say whether a finding comes from a hardware manual, a physical
measurement or behavior observed in a reference model. Manuals are in
`Obsidian/Amiga/Reference/`. Imported models and vectors are in `ref_src/`.

For planning, test design, implementation and review, consult the
[knowledge tools guide](.agents/references/knowledge-tools.md) when graph
navigation, RAG retrieval, hardware research or a GUI screenshot would help.
The guide explains which operations read data and which update indexes or
refresh graphs. To inspect a Mermaid diagram in Markdown, use
[ta-render-mermaid](.agents/skills/ta-render-mermaid/SKILL.md) and open the
generated PNG with the local image viewer.

## Verification and Reporting

After fixing a defect found by a test, rerun only the tests that exposed it
and any tests affected by the fix, unless the selected verification step
requires a broader run.

Before reporting the work as finished, compare the diff with the request.
Report what you checked, which inputs you used and what you found. Say which
results come from earlier runs and which conclusions come from inspection.
Confirm readiness only when the required checks pass and their inputs still
support the delivered changes. Name any failed check, missing result or change
to the inputs that prevents you from confirming readiness.

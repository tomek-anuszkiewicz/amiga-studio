# Amiga 500 Emulator: Agent Instructions

## Shared Contract

Work within the outcome the user requested and make the technical changes it
requires. Investigate when the user asks for inspection. When they ask for
implementation, edit within the agreed scope. Preserve unrelated files, staged
versions, user data and other work in progress. This is a private project before
release. Choose the simplest implementation that meets current requirements and
finish internal migrations in the same change.

Before the first public release, development builds may reject save states
created by earlier builds. Add migration support for those saves only when
the engineer explicitly requests it.

Start implementation or repair only when the engineer explicitly requests a
change. Treat questions, objections, feedback and requests for explanations as
discussion, with read-only inspection as needed. When the engineer pauses work
for discussion, resume edits only after they explicitly ask to continue.

Start each task with the opening overview in
[General Architecture](Obsidian/Amiga/Design/General%20Architecture.md) and
identify which system boundaries the task touches. Follow the relevant
[architecture guidance](#task-specific-rules-and-navigation). Read the relevant
requirements before designing or editing. Use nearby code for examples. Base
decisions about behavior on the specifications and what hardware sources
establish. The standards for your work apply even if you have not opened the
detailed review checklists. Fix issues within the scope of the work you were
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

An extra safeguard changes the scope if it alters execution timing, failure
handling, or the work done on a frequently executed path. Retries, early buffer
drains, extra checks on every emulated cycle, and changes to execution loops
can have these effects. If the approved requirements do not call for the
change, explain the concrete scenario and get explicit approval before
implementing it. Use the same rule for repairs prompted by tests or review.

If the user's intent to include additional work is unclear, get approval before
starting it. Explain whether approved work can continue without that change.

When a change requires approval, the main session asks one direct question in
plain language. State the current rule or behavior, describe the proposed
change, and explain why it is needed and what would happen in practice. Ask
whether the user approves the described change. Provide a diff only on request
or during review.

Record the user's decision in the governing plan, if one exists, before
starting the dependent work. Continue any independent work already approved.
Follow the specific requirements for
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

- Apply these rules in conversation, when writing or editing repository
  artifacts such as documentation and code comments, when choosing code names
  and when summarizing delegated work.
- Help the reader understand the system well enough to use or maintain it.
- The main session addresses the user as an experienced software engineer who
  knows the project's goals and workflow and may be new to the part of the
  project under discussion.
- In documentation, give the intended reader the context and vocabulary they
  need for their task.

#### Explain how the system works

- Explain what a mechanism is for before describing how it works.
- Start with a typical user action and follow what happens step by step.
- Say what each component receives, what it does and what it passes on.
- Explain what data a component reads or changes when that affects the result.
- For a defect, show where the behavior goes wrong and what the user sees.
- Give a concrete example when it helps the reader follow the sequence or
  understand a consequence.
- Choose familiar words, established technical terms and official names that
  express the behavior precisely.
- When introducing a project-specific or unfamiliar term, explain immediately
  what it means here using concrete actions, data or results.
- Explain the behavior before pointing to its implementation in a script,
  file, function or field.
- Use identifiers to point to code and established words to explain concepts.
- When an exact name helps the reader find or use something, explain what it
  refers to and format it as code.
- Choose code names that describe what each item does or represents.

#### Write and edit for the reader

- Give the reader enough context in the text itself to follow how the system
  works, what changes and how to check the result, as relevant. Write so the
  reader can follow the explanation without consulting source files, other
  plans or documentation, or reconstructing prior discussions. Use links to
  help readers find details or supporting evidence.
- When a reader needs to follow a step, say who acts, which file or data they
  use, what permits the action and what shows that it is finished.
- Keep simple replies short. Explain the workflow when the reader needs it.
- Remove redundant wording and keep the steps and reasons the reader needs
  to follow the explanation.
- When editing, preserve approved requirements, the reasons for decisions,
  supporting evidence and where it came from.
- Keep conditions, exceptions and the limits of earlier observations and checks.
- Verify revised claims against their sources. State conclusions with the
  certainty the evidence supports.
- Say what a setting specifies, what someone actually did and what they observed.
- Before attributing an effect to a setting, check whether an action is needed
  to produce it or an observation is needed to confirm it.
- Report any uncertainty you cannot resolve.

#### Report outcomes and open work

- Lead with the outcome. Explain what you did and why.
- Say what the relevant sources and checks establish and what you infer.
- Explain what a delegated result means for the user before presenting the
  technical report.
- State any conditions that a test or diagnostic check introduced.
- Describe proposed behavior as future work.
- Identify any test, observation or decision still needed.
- If a rule or source leaves a decision open, say what condition or observation
  would settle it and what depends on it.
- When asked what remains, reconcile the task's plan with the latest findings,
  check results and decisions. Recheck questioned conclusions, say what still
  holds, correct errors and identify what remains unknown.

#### Run Game FPS without taking focus

Run Native and Browser Game FPS in normal windows behind the applications in
use, with keyboard focus and mouse control left with the user. A fully covered
Browser Game window stays in its normal window state. An inactive window or a
focus change is an expected condition. Continue the run without asking the user
to activate, uncover or move the test window. Use the case's regular checks for
delivered input, guest progress, timing and other failures.

#### Hand over mouse or keyboard control

- Tell the user before you start or resume controlling the mouse or keyboard.
- Stop sending input when the user takes over.
- When you finish, including after an interruption or recoverable error, follow
  the tool's documented step to end the session or release control before
  starting unrelated work.
- Wait for confirmation before telling the user, in their language, that control
  has ended and they can work normally.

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
| Prepare or update a plan, including after discussing a change | [TA-WF-Main-plan-change](.agents/skills/TA-WF-Main-plan-change/SKILL.md) | Save each requested plan with its agreed scenarios and acceptance criteria in `.agent/tasks/` and link it in the reply. Give a chat-only draft if the user asks for one. |
| Execute an approved plan | [TA-WF-Main-implement-task](.agents/skills/TA-WF-Main-implement-task/SKILL.md) | Unstaged changes, results of tests for the changes and a coverage assessment |
| Commit and integrate selected work | [TA-WF-Main-commit-changes](.agents/skills/TA-WF-Main-commit-changes/SKILL.md) | Selected commits and actual local integration outcome |
| Verify delivered work on master | [TA-WF-Main-verify-master](.agents/skills/TA-WF-Main-verify-master/SKILL.md) | Ordinary tests, gates, independent review findings, corrective commits and the verified master commit when readiness is established |
| Close tasks, with publication if requested | [TA-WF-Main-close-task](.agents/skills/TA-WF-Main-close-task/SKILL.md) | Archived records, removal of task branches, worktrees and completed plan copies that pass the removal checks, plus confirmed publication when selected |

Start an approved plan with Implement Task. For production changes, implement
and check compilation of the affected production targets before designing or
editing the affected tests. The planner records the detailed design in the same
primary plan. Follow [Implement Change](.agents/skills/TA-WF-Step-implement-change/SKILL.md)
for standalone work and repairs, and
[Design Tests](.agents/skills/TA-WF-Step-design-tests/SKILL.md#review-affected-assertions)
for preserving existing test protection.
When the user selects implementation, local delivery and final verification
together, run Implement Task, Commit Changes and Verify Master in order. Run
only the stages the user requested and keep each within its selected scope. If
a required step fails or lacks the result its skill requires, stop the work
that depends on that step. Report the failed check or the specific result still
needed.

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

Choose the model and reasoning effort from the work the agent must do. Use
the approved requirements and expected check from the plan when available.
For a correction, also use the previous result or finding to identify what the
agent still needs to resolve. For each setting, use the first applicable choice.

1. The user's explicit choice for that assignment.
2. The settings that fit the assignment under the criteria below.
3. The default given by the selected skill.
4. The role default in the table.
5. The project `[agents]` default in `.codex/config.toml`.

If the user specifies only one setting, use this order for the other setting.

- Start `TA-planner` on `gpt-6.3-astra` with `high` for change planning and
  detailed test design, including bounded assignments.
- Start `TA-implementer` on `gpt-6.2-sol` with `high` for implementation,
  optimization, writing tests and repairs, including bounded assignments.
- For other roles, use `gpt-6.2-sol` with `medium` for bounded work with a
  clear approach, understood interactions, a defined result and an independent
  way to check it. Examples include straightforward documentation edits and
  checking a single named assertion or reported finding. Use these settings for
  selected command runs and coverage measurements.
- For other roles, use `gpt-6.2-sol` with `high` for diagnosis when the cause
  is unclear, to reconcile sources or resolve ambiguity in technical documentation
  or hardware research, and for independent full reviews of significant changes.
- Use `xhigh` on the selected model when `high` leaves a specific reasoning problem
  unresolved or relevant comparative evidence justifies the higher effort for
  the assignment.

Use the more demanding setting when its criteria also apply. Use hardware
names and paths to find the behavior, then assess the work required.

| Role | Default model | Default reasoning effort |
| --- | --- | --- |
| `TA-planner` | `gpt-6.3-astra` | `high` |
| `TA-implementer` | `gpt-6.2-sol` | `high` |
| `TA-code-reviewer` | `gpt-6.2-sol` | `high` |
| `TA-doc-reviewer` | `gpt-6.2-sol` | `high` |
| `TA-doc-updater` | `gpt-6.2-sol` | `medium` |
| `TA-hardware-researcher` | `gpt-6.2-sol` | `high` |
| `TA-test-runner` | `gpt-6.2-sol` | `medium` |

For a retry, apply the same role criteria to the work that remains. A tool
restart, transient failure or directly specified correction can use `medium`
when the assignment meets the criteria for `medium` above.
If the underlying defect persists after a substantive fix or a check reveals new
uncertainty, reassess at `high` on the selected model. Use `xhigh` when its
criteria apply.
If progress depends on an unavailable tool or asset, or on an engineer decision,
report what is missing and which work depends on it.

Before every launch, including those for corrections or resumed work, announce
the role, model and reasoning effort, with a short reason for the choice. Give
the agent the selected skill, checkout, requirements, current plan and findings,
scope of permitted edits and the result to return. Start with a fresh context
(`fork_turns = "none"` where supported) and supply both `model` and
`reasoning_effort` as arguments to the spawn tool. The assigned planner
carries out the selected planning or test-design operation directly.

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

Use the relevant architecture sections when planning, implementing or
reviewing work that touches a system boundary. For work involving host
services, Exchange, or the execution loops, read
[Application runtime](Obsidian/Amiga/Design/General%20Architecture.md#application-runtime).
Trace the affected path in the specification and current code. Identify who
owns the state, what crosses the boundary, and when each side acts. Check how
often new work would run. Keep host work at the existing application
boundaries, preserve emulated timing and account for the cost of work added
to frequently executed paths. Support performance claims with comparable
measurements.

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

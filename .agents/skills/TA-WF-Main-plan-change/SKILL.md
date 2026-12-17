---
name: TA-WF-Main-plan-change
description: Prepare or update a change plan in .agent/tasks/ with its scope, agreed scenarios, acceptance criteria, risks and decisions.
---

# Plan the selected change

The main session assigns `TA-planner` to create or amend the plan. It supplies the
current requirements and decisions and brings unresolved choices back to the
user. The assigned planner carries out the procedure directly. Follow the
[subagent policy](../../../AGENTS.md#subagent-assignment-and-model-selection)
when making the assignment.

Apply the [result contract](../../references/workflow-contract.md), shared
[information hierarchy](../../references/information-hierarchy.md),
[specification compliance](../../references/spec-compliance.md) and genre-appropriate
[prose criteria](../../references/narrative-criteria.md).

When planning changes to internal APIs, schemas, configuration or generated
formats, apply the [migration contract](../../references/internal-migrations.md)
before defining scope. Plan for the new version. Include backward compatibility,
migration of existing data or upgrade instructions only when the user explicitly
requests that work or a documented external contract requires it. Record the
effect on existing user data and preserve approved decisions about handling it.

Read the selected requirements and relevant architecture. Before defining acceptance
criteria and scenarios, search the [review decisions register](../../references/review-decisions.md)
by subject and owning requirement. Check the entries that cover the change against the current
requirements and plan inputs. Identify the starting state, intended behavior and
unresolved choices. Preserve existing decisions and unfinished work when amending
a plan. Include requirements, the work needed to meet them, acceptance criteria
and deployment actions the engineer requested or explicitly approved in the
discussion. Record each unresolved approval as an open decision with its
proposed change, supporting evidence and the steps that depend on it. Give the
main session a direct question for the engineer that states the current rule,
the proposed change, why it is needed and what it would affect. The main
session records the engineer's explicit decision. Add the proposed change to
the approved scope only after the engineer authorizes it. Follow the [scope approval rule](../../../AGENTS.md#approval-for-scope-changes).

## Describe the change

Name the affected component and the concrete change in the plan title. Keep
changes together when they can be delivered and checked together. Use phases
when the order reflects an actual dependency or a checkpoint agreed with the
engineer.

Plan each change so implementation can begin as soon as the engineer authorizes
it and continue through all planned steps and acceptance checks. If a missing
prerequisite, an unresolved decision, or an agreed checkpoint prevents continuous
execution, propose smaller plans. Identify which plan can start immediately,
what each plan delivers and how to verify it, and what must happen before each
later plan can start.

Immediately below the plan title, answer these questions in a short list.

1. **What are we doing?** Name the change or deliverable in one sentence.
2. **Why are we doing it?** State the problem it solves or the result we want.
3. **What exactly will we do?** List the changes or actions in scope, with one
   short bullet per item. Name what we will add, change, investigate or test.
4. **How will we know it’s done?** For implementation tasks, list the acceptance
   criteria, with one short, verifiable expected behavior or result per bullet.

Put supporting detail and scenarios after this opening. Refer to the listed
acceptance criteria when describing how to verify them. Include enough context
in the plan itself for an experienced software engineer new to this part of
the project to understand the proposed change, what results to expect and how
to verify them. Apply the shared
[intended reader criteria](../../references/narrative-criteria.md#read-the-text-as-its-intended-reader).

Group the work by component or responsibility. Explain what each group must
deliver and why. Describe which component owns the affected state, where each
action runs and what data or requests cross the relevant interfaces. Record the
boundaries and any ordering, timing or compatibility constraints the work must
satisfy.

Specify a particular mechanism only when an approved design or requirement
depends on it or the engineer has chosen it. Record the reason and label
illustrative options as examples. The implementer chooses routine details
within the approved scope and constraints, including names for new private
helpers, types and fields, local representations and algorithms.

## Record scenarios and hand off the plan

Record the agreed behavior, scenario, expected outcome and acceptance criteria
so the next assignment can tell what the implementation must achieve. Apply
[scenario approval](../TA-WF-Step-design-tests/SKILL.md#scenario-approval).
On amendment, preserve unaffected scenario IDs and any approved test design
that still applies. Identify superseded expectations. For production changes,
[Implement Task](../TA-WF-Main-implement-task/SKILL.md) assigns detailed test
design after the affected production targets pass compilation checks. The
planner then uses the actual code to choose the suite, fixtures, observations
and assertions and records them in this same primary plan.

A request to prepare a plan authorizes saving it. Use the requirements and
decisions from the discussion. Write each requested plan and its agreed scenarios
in one English Markdown file under `.agent/tasks/`. When first saving
a plan, use `YYYY-MM-DD_HH-MM-SS-<task-name>.md`. Take the date and 24-hour time
from the local clock at creation. Use two decimal digits for each field after
the year. Choose a short lowercase English task name and separate its words
with hyphens. When updating an existing plan, edit its file and incorporate
scenarios and approved design still in scope from any older linked test-design
document. If the user asks for a chat-only draft, present the plan and
scenarios in the conversation.

When it receives the saved plan, the main session follows the
[task status rules](../../references/workflow-contract.md#task-status-in-the-primary-plan)
to record or reconcile the status in the primary plan. Keep prior status and
decisions when amending an older plan.

The planner returns the summary, risks, decisions and path of each saved plan
to the main session. Report unresolved behavior and approvals still needed.
Before handing over each saved plan, the main session assigns
one wording-only pass to `TA-doc-updater` using
[Update Docs](../TA-WF-Step-update-docs/SKILL.md). Give the updater the saved
plan with its test scenarios as the only editable file. The updater first
reads the plan on its own to find passages where the reader would need more
context or would have to guess what a term means. The updater fills those gaps
from approved requirements and recorded facts. At first use, explain a
project-specific term through the action, input or result it refers to, then
give the exact name if it helps the reader find it. Ask the planner or main
session about passages whose meaning remains unclear. Preserve requirements,
scope, decisions, open questions, operational status, scenario IDs, inputs,
assertions and expected results.
For chat-only drafts, the planner supplies the complete draft directly.
Before presenting a plan or draft, the main session checks that it provides
the context needed to understand the change, expected results and checks.
Compare the wording diff for saved plans with the planner's result. Check the
final scope, phases and checks against the engineer's decisions, including the
approved test scenarios. Resolve discrepancies before handoff. Link each
saved plan in the reply and report any wording pass that could not finish.

Planning ends with the plan and reconciled scenarios. It requires no telemetry
registration, checkout provisioning or implementation.

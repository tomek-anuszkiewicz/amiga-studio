---
name: TA-WF-Step-design-tests
description: Design meaningful scenarios and observations for agreed software behavior without writing tests or production code.
---

# Design the selected tests

Apply [the result contract](../../references/workflow-contract.md).
The main session assigns standalone requests to `TA-planner` under the
[subagent policy](../../../AGENTS.md#subagent-assignment-and-model-selection).
Within `TA-WF-Main-plan-change`, the assigned planner designs the scenarios and
expected observations as part of the same assignment. The implementer writes
the executable tests.
Keep the design within the authorized output. Use the shared
[rules for where plans and supporting records belong](../../references/information-hierarchy.md)
and [prose criteria](../../references/narrative-criteria.md). Apply the shared
[testing criteria](../../references/testing-criteria.md), including test
placement, parallel isolation, justified serial cases, domain fixture limits
and independent expected results.

## Scenario approval

The engineer explicitly approves each planned test scenario, including additions
within approved behavior. Use approval already given in the discussion. For
each unapproved scenario, tell the main session what it would check and why
it is needed. The main session obtains approval before the planner adds the
scenario to a plan or the implementer writes the test. When a plan governs
the work, the main session checks that it includes the agreed scenario before
the implementer writes the test.
Keep the existing runs and gates that the selected workflow requires.

## Design procedure

1. **Identify what the change can break.** Read the agreed requirements and
   nearby tests. Trace changed paths, data, settings or behavior to the places
   that use them. Name the failure the change could introduce at each affected
   use and check which earlier results still apply. For a file move, plan to
   compare its bytes and any settings that affect how it is used. If they
   match, reuse evidence about the file's behavior where the code and
   assertions that produced that evidence still apply. Check how the affected
   readers and build steps resolve the new path.
2. **Choose the smallest check that can reveal each failure.** For every
   selected command, explain what could fail because of the change and which
   assertion would catch it. Inspect references where source inspection
   establishes the expected result. Plan a focused test or build when the
   observation depends on execution. Use a larger scenario when a focused
   check would miss an affected interaction. For each agreed scenario, name
   its owning suite, starting conditions, fixture, action, expected observation
   and independent source.
3. **Record when each result remains valid.** Within Plan Change, keep the
   scenarios, justifications and acceptance criteria in the plan. For
   standalone test design, use the selected output and cite the exact input
   revision when it comes from a saved plan. Identify the inputs and
   assertions each result depends on so the implementer can select what to
   repeat after an edit or merge. Retain unaffected scenario IDs when amending
   a plan and identify superseded expectations. Record existing protection,
   scenario IDs, proposed assertions, independent expectations and open
   decisions in the structured result. Report any newly identified
   [protected effect](../../references/protected-verification.md#protected-verification).

The planner stops after the test design. Do not write code, run tests, measure
coverage or delegate. Mark blocked scenarios and return `blocked` for missing
behavior or approval.

When a standalone assignment saves or edits a Markdown file, the main session
finishes with one wording-only pass by `TA-doc-updater` using
[Update Docs](../TA-WF-Step-update-docs/SKILL.md). Give the updater only the saved
file and preserve requirements, scenario IDs, inputs, assertions and expected
results. The main session checks the diff against the planner's result and
reports a pass that could not finish. Within Plan Change, its final pass covers
the plan and test design together.

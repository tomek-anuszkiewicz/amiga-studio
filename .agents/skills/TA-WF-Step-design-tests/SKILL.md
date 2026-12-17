---
name: TA-WF-Step-design-tests
description: Design meaningful scenarios and observations for agreed software behavior without writing tests or production code.
---

# Design the selected tests

Apply [the result contract](../../references/workflow-contract.md).
The main session assigns standalone requests to `TA-planner` under the
[subagent policy](../../../AGENTS.md#subagent-assignment-and-model-selection).
Plan Change records the agreed scenarios and expected outcomes. For work
that changes production code, the main session assigns detailed design after
the affected production targets pass compilation checks. Give the planner the
agreed scenarios and acceptance criteria, the changed code and the compile
result that covers it. Reuse earlier approved scenarios and design where they
still apply. For test-only work, use the current code as the design input. The
implementer writes the executable tests.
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

## Review affected assertions

Read the implementation and the existing assertions it affects, including tests
whose sources are unchanged. For each affected assertion, identify the behavior
the requirements still call for and the wrong result the assertion would catch.
Keep that protection by selecting an observation that works with the changed
code. When an assertion served only to exercise an internal mechanism confirmed
to be removed, identify the assertion and its test-only setup for removal.
Use the remaining behavior as the basis for fixtures and assertions. Avoid
recreating the removed mechanism in tests to carry forward the old check.

Explain any loss of acceptance evidence or coverage. Apply
[protected verification](../../references/protected-verification.md#protected-verification)
before removing or weakening a check, including one that appears obsolete.
Where approval is required, the main session obtains it before the dependent
edit. Keep agreed behavior and scenario coverage in the design.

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
3. **Record when each result remains valid.** For planned work, record the
   detailed design and its rationale with the scenarios and acceptance criteria
   in the same primary task plan. For standalone test design, use the selected
   output and cite the exact input revision when it comes from a saved plan.
   Identify the inputs and assertions each result depends on so the
   implementer can select what to repeat after an edit or merge. Retain
   unaffected scenario IDs when amending a plan and identify superseded
   expectations. Record existing protection,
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
reports a pass that could not finish.

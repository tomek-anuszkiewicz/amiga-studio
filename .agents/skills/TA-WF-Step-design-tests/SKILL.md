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
Start with the selected requirements or plan. Review the affected interactions
and scenarios to see which existing tests protect them. Keep the design within
the authorized output. The user can include test design in a combined planning
assignment. Use the shared
[rules for where plans and supporting records belong](../../references/information-hierarchy.md)
to place the test design.
Use the shared [prose criteria](../../references/narrative-criteria.md) for clear
scenarios, observations and decisions without imposing an article structure.

1. Read the behavior contract and nearby tests. Apply the shared
   [testing criteria](../../references/testing-criteria.md), including test placement,
   parallel isolation, justified serial cases, domain fixture limits and independent
   expected results.
2. For each requirement and interaction, identify tests that can be reused and
   gaps those tests leave. Select a few meaningful scenarios. For each, state
   the behavior it protects, the starting conditions and action, and what and
   how the test can observe. Cite the independent source for the expected
   result. Identify the owning suite and what its fixture must supply to make
   the scenario repeatable.
   Avoid per-function quotas, exhaustive catalogs and speculative fixture
   frameworks.
   Agree on the scenarios before the selected implementation begins. Ask the
   caller to decide on new scenarios outside the approved scope. A test-design
   assignment stops before implementation, and a code edit does not always
   require a separate test-design assignment.
3. Within Plan Change, put the scenarios, expected observations and acceptance
   criteria in the plan, using the output selected by Plan Change. For standalone
   test design, use the selected output and cite the exact input revision when
   it comes from a saved plan. When amending a plan, retain unaffected scenario
   IDs and identify superseded expectations. Record existing protection, scenario IDs,
   proposed assertions, independent expectations and open decisions in the
   structured result. Report any newly identified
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

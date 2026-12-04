---
name: TA-WF-Step-review-tests
description: Independently assess assertions, missing scenarios, test outcomes and required verification gates. Check whether earlier results still apply. Stop after the assessment.
---

# Assess what tests protect and what checks confirm

Apply the [result contract](../../references/workflow-contract.md),
[independent review contract](../../references/review-common.md) and
[criteria for tests and verification](references/tests-and-verification.md).
The coordinating session assigns the `tests` review to `TA-code-reviewer`.
The reviewer assesses the tests in a fresh context independent of the author.
Give the reviewer the approved
requirements and scenarios, the exact before and after versions, the production
and test diff, affected interactions and any relevant uncommitted inputs.
Include the selected tests and proposed grouping of changes when relevant.
The reviewer starts with those inputs and, during Verify Master, uses ordinary
test and gate results as they arrive. For a focused reassessment, include
the repaired finding IDs, changes and affected interactions even when another
reviewer raised the original finding.

1. Trace independent expectations and observable assertions to the behavior and
   interactions they protect. Inspect selected tests, fixture limits, missing
   planned scenarios and weak assertions under the shared
   [testing criteria](../../references/testing-criteria.md).
2. In Verify Master use ordinary test and gate results with the source
   assessment. A standalone review with expressly selected coverage assesses
   the supplied measurement and its limits using the shared coverage criteria.
   Report missing measurement inputs for that standalone scope.
3. Check the required gates against the actual commands, exit status and output
   scope. To reuse an earlier result, compare the code, tests, fixtures, relevant
   build and gate settings, and test selection for that run with this candidate.
   Record why the result still holds despite any differences. If a required
   check lacks a passing result for the candidate, name it, its actual status and the
   conclusion that awaits its result. Update those conclusions as results
   arrive. Check the required approvals for protected changes and whether the
   results cover the combined change.
4. When a behavior lacks test protection, explain the consequence and propose
   a meaningful scenario. Give the expected observation and assertion, and
   show what supports that expectation independently of the code under test.
   Say whether the scenario fits the approved task. Propose a
   test only when it adds meaningful protection.
5. Return the scope you inspected, scenario assessments, stable finding IDs,
   observations, check results, limits and unresolved decisions. When the sources
   or results establish where a problem comes from, classify the finding as an
   implementation defect, a missing planned scenario, a repair regression or
   an integration-only issue.

Stop after assessment. Do not collect coverage, add tests, repair source, dispatch
work or claim approval from a completed audit alone. Preserve supplied finding
IDs when reassessing corrections.

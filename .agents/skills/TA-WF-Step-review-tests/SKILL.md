---
name: TA-WF-Step-review-tests
description: Independently assess assertions, missing scenarios, test outcomes, required verification gates and evidence freshness without repairs or measurement execution.
---

# Assess test protection and verification evidence

Apply the [result contract](../../references/workflow-contract.md),
[independent review contract](../../references/review-common.md) and
[tests and evidence criteria](references/tests-and-evidence.md).
The coordinating session assigns the `tests` review to `TA-code-reviewer`,
which assesses test protection in its own independent context. The assignment
includes approved requirements and scenarios, the exact baseline and candidate,
the production and test diff, affected interactions and material pending inputs.
It also includes the selected test scope and proposed grouping of changes when
relevant. Begin source assessment on those inputs. In Verify Master, use ordinary
outcomes and gate results as they arrive. For a focused reassessment, include
the repaired finding IDs, changes and affected interactions, even when the
original finding came from another reviewer.

1. Trace independent expectations and observable assertions to the behavior and
   interactions they protect. Inspect selected tests, fixture limits, missing
   planned scenarios and weak assertions under the shared
   [testing criteria](../../references/testing-criteria.md).
2. In Verify Master use ordinary test and gate evidence with the source
   assessment. A standalone review with expressly selected coverage assesses
   the supplied measurement and its limits using the shared coverage criteria.
   Report missing measurement inputs for that standalone scope.
3. Check required gates, actual commands, exit status, output scope and freshness
   against this candidate. Failed, missing, interrupted or unrun checks cannot
   establish readiness. Identify conclusions that need pending or refreshed
   evidence, and reconcile them with actual outcomes. Check applicable protected
   change approvals and assess whether evidence covers the combined change.
4. When a behavior lacks test protection, explain the consequence and propose
   a meaningful scenario. State the independently expected observation and
   assertion, and say whether the scenario fits the approved task. Propose a
   test only when it adds meaningful protection.
5. Return the scope you inspected, scenario assessments, stable finding IDs,
   actual evidence, limits and unresolved decisions. When the evidence supports
   an origin, classify the finding as an implementation defect, a missing
   planned scenario, a repair regression or an integration-only issue.

Stop after assessment. Do not collect coverage, add tests, repair source, dispatch
work or claim approval from a completed audit alone. Preserve supplied finding
IDs when reassessing corrections.

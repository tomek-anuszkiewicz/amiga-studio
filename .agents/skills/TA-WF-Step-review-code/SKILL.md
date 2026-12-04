---
name: TA-WF-Step-review-code
description: Coordinate independent reviewers for selected code changes, test protection and affected documentation, and return their findings without repairs.
---

# Coordinate the selected code review

Apply the [result contract](../../references/workflow-contract.md) and
[independent assessment criteria](../../references/review-common.md).
The main session coordinates independent review assignments for the selected
checkout, change scope, requirements and available test results. Assign review
work to agents independent of the author. Implement Task returns its own test
and coverage assessment. Invoke this review when selected, including within
[Verify Master](../TA-WF-Main-verify-master/SKILL.md).

Choose the reviews based on what the change affects.

- Use [TA-WF-Step-review-behavior](../TA-WF-Step-review-behavior/SKILL.md) for
  behavior, specification compliance and affected interactions. A selected stage-wide
  assessment includes unchanged affected code and the full static semantic check.
- Use [TA-WF-Step-review-architecture](../TA-WF-Step-review-architecture/SKILL.md)
  for architecture, ownership and internal migrations.
- For changes to code or tests, assign a separate tests reviewer using
  [TA-WF-Step-review-tests](../TA-WF-Step-review-tests/SKILL.md). The reviewer
  assesses scenarios, fixtures and assertions, and proposes tests where they
  add meaningful protection. For Verify Master, supply ordinary test outcomes
  and required gate results as they arrive. For a standalone review, supply
  coverage reports when the caller explicitly selects them.
- Use [TA-WF-Step-review-docs](../TA-WF-Step-review-docs/SKILL.md) when the change
  affects Design documentation, requirements or instruction ownership. The
  reviewer checks that the documents retain useful knowledge. If the assignment
  includes Design documentation, follow Review Docs to run the full audit of
  Design links and metadata and report its results.

After a repair, follow the [review rules for corrections](../../references/review-common.md#review-after-correction)
for the findings the caller selected and the interactions the repair affects.
Include the tests reviewer if the repair changes what the tests protect, even
when the assertions themselves are unchanged. Compare the earlier and repaired
code, affected callers, tests, fixtures, settings and selected checks. Retain
earlier assessments and results when you can identify their original scope and
explain why their conclusions still hold despite the differences. If the earlier
scope is unknown, recover it from the review record or widen the reassessment
to cover the affected changes.

Assign documentation review to a `TA-doc-reviewer` in a fresh, independent
context. Assign each other selected review to a `TA-code-reviewer` in its own
fresh, independent context.
The tests reviewer has a separate context from the author and the other
reviewers. Start source inspection when the reviewer has the scope, baseline,
candidate, relevant requirements, production and test diff, uncommitted changes
that could affect the assessment, and affected interactions. Coordinate source changes with the reviewer
and refresh affected assessments. Send the actual test and gate results as
they arrive. If a conclusion depends on a required result that is missing or
no longer applies, record what is needed and leave the verdict open on that
point. Leave each reviewer to reach an independent conclusion from the assigned
sources and results.
Launch each reviewer as soon as the session can give them a separate context
and the required inputs. If the session cannot provide an independent context,
report which independent review could not run.

Collect the reviewers' findings and structured results. Retain each distinct
issue, its original ID, candidate, scope, consequence and a reference to the
source or result behind it when reconciling overlapping claims. Give the main session the affected tasks
and the sources or results needed to [update each primary plan](../../references/workflow-contract.md#task-status-in-the-primary-plan)
before reporting. A joint review can supply those details in one shared report.
Report the combined assessment in plain language, including unreadable inputs,
uninspected scope and missing results. Use the shared result contract for any
requested saved result.
There is no mandatory four-reviewer set, routing ledger or candidate seal.

Stop after review. Do not repair, stage, commit or start another stage. An outer
implementation/verification assignment may separately include a corrective pass.

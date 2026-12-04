---
name: TA-WF-Main-verify-master
description: Verify delivered work on local master with full English scans, ordinary tests, required gates and challenged independent review, with up to two scoped corrective passes.
---

# Verify the delivered change on master

Apply the [result contract](../../references/workflow-contract.md). The main
session coordinates the selected assessment directly in the primary checkout on
`master`. Identify the delivered changes, approved requirements, applicable
pending files, requested test selection and any available plan and task context.
Preserve unrelated working files and index entries. If task resources are
unavailable, use retained evidence or the delivered Git changes and report any
missing inputs. Use the [subagent policy](../../../AGENTS.md#subagent-assignment-and-model-selection)
for each assignment, including repairs.

Use the
[direct vocabulary addition rules](../../references/workflow-contract.md#vocabulary-only-maintenance)
when adding words. Follow the steps below for the verification already required
by the delivered change. A vocabulary addition alone triggers no scan, check,
review or corrective pass.

## Select the master scope

Identify the master commit and all delivered changes under review. After a
prior publication, recover the last recorded verified and confirmed published
cutoff from the archived task plans and confirm it is an ancestor of the
selected master commit. Review the changes from that cutoff through the
candidate, including commits reached through merge parents, merge resolutions
and affected interactions. A remote tip set by another actor supplies no
verification evidence. If the recorded cutoff cannot be established, assess
the unaccounted changes from a supported base or report the missing input.
That range scopes review. Run full checks where required.

## Start source review and collect round evidence

1. Use [TA-WF-Step-review-code](../TA-WF-Step-review-code/SKILL.md) to dispatch
   the applicable fresh reviewers as slots and source inputs become available.
   Supply the baseline, candidate, approved requirements, production and test
   diff, relevant pending inputs and affected interactions. The tests reviewer
   starts with the scenarios, fixtures and assertions, including existing tests
   that protect changed callers. Supply ordinary test and gate outcomes as they
   arrive. Have the reviewer identify conclusions that depend on pending, stale,
   missing or failed evidence. Reconcile those results with source review.
2. Run the full [English operation](../TA-WF-Step-correct-english/SKILL.md) on
   master for the initial round and after each corrective pass, even when the
   delivered change contains no eligible text. Coordinate early reviewers and
   edits so each assessment has identifiable inputs. Recheck passages or other
   inputs changed by the operation. After it, use
   [TA-WF-Main-commit-changes](../TA-WF-Main-commit-changes/SKILL.md) to commit
   authorized language and vocabulary edits and the selected repairs on master.
   Preserve unrelated changes and index entries. Unresolved required language
   findings or scan errors leave readiness unverified.
3. For the initial round, have `TA-test-runner` run the applicable ordinary
   tests and gates directly on master. Select `commit --no-coverage` through
   [TA-WF-Step-verify-commit](../TA-WF-Step-verify-commit/SKILL.md) by default,
   including for an initial prose-only delivery. Narrow the checks only when the
   engineer selected narrower scope. Run milestone vectors here only when
   expressly selected. The verifier's Python regression tests may exercise
   their isolated coverage fixtures. Master readiness uses ordinary test
   outcomes, gates and source assessment. Keep implementation coverage reports
   with the implementation results. Use the
   [verifier profiles](../../../tools/verify/README.md#completion-verification)
   for command details and
   [decision RD-002](../../references/review-decisions.md#rd-002-uncommitted-changes-during-final-verification)
   to decide whether pending working files affect the evidence.
4. For each round, collect the attributable results of the due checks after
   the English operation and scoped commits. Coordinate with the implementer
   and runner to avoid duplicate checks on matching inputs. Keep required
   reproductions or runs under different conditions. Give reviewers refreshed
   evidence where an earlier assessment relied on changed source or outcomes.

## Review, challenge and repair

In each round, send reviewer findings and reported check failures with their
evidence to a fresh independent `TA-code-reviewer` using
[TA-WF-Step-challenge-findings](../TA-WF-Step-challenge-findings/SKILL.md).
Record problems in the primary plan as the main session receives them. For
each finding, record the decision and what supports it. Keep finding IDs,
failed checks and earlier attempts. Name the confirming check or review for
each fixed issue and name the scope and basis of accepted evidence, dismissals
and deferrals. A challenge verdict leaves actual check results as recorded.
For shared verification, follow the
[task status rules](../../references/workflow-contract.md#task-status-in-the-primary-plan)
to update each affected plan before reporting.

When the evidence covers all delivered changes, record the exact verified commit.
Otherwise, group supported in-scope fixes into at most two corrective passes
using [TA-WF-Step-implement-change](../TA-WF-Step-implement-change/SKILL.md).
Send the implementer the finding IDs, failures, approved behavior and write
scope. Work directly on master. Return missing requirements, protected changes
and out-of-scope work for the engineer's decision before dependent work.

After either pass, including the second:

1. Compare the correction with the last applicable review and trace affected
   callers, fixtures, reference data, targets, shared build inputs and gate
   policy. Reuse evidence only where its original scope and inputs, material
   differences and continued applicability are documented. Recover missing
   review scope or widen the assessment up to the entire delivery as needed.
2. Run the English operation and collect the due ordinary tests and gates on
   the resulting inputs. Repeat failed checks and those affected by the change.
   One isolated case can need an exact selection, a shared fixture can need its
   suite and a shared build input can need all affected consumers. Use
   `commit --no-coverage` when the full profile is due, including checks run
   by the implementer during this stage. A wording correction can leave current
   executable results applicable and require only passage and reference review,
   the English operation and the prescribed recursive Design link and metadata
   audit with justified evidence reuse.
3. Give fresh reviewers the repaired finding IDs, changes since the prior
   assessment and affected interactions. Reopen tests review when protection
   changes, including where the test source stayed the same. Use checks alone
   when all independent assessments remain applicable. Follow the
   [review procedure after a correction](../../references/review-common.md#review-after-correction)
   and challenge the new findings and reported failures.

Return required failures, unresolved findings and missing evidence when a
decision or work beyond the remaining allowance is needed.

## Record the verified cutoff

Once all required test and review evidence and decisions about the findings
apply to the delivered changes, record the exact master commit P they cover. Recording it
starts no additional scan, test or review round.
In the primary plans, give its full SHA, included changes, required checks
and reviews, evidence locations, restrictions and findings resolved or
explicitly accepted for that scope. Compare the actual evidence inputs with
P, including applicable pending files. Identify differences in source,
tests, reference data, build inputs and policy inputs, and record which
results apply and why. If a difference affects a result, verify it on inputs
that support P.
[Decision RD-002](../../references/review-decisions.md#rd-002-uncommitted-changes-during-final-verification)
allows evidence to remain usable when the pending files are unrelated to it.

Later unrelated commits leave P's results in place. If a later commit fixes
a required issue, refresh affected checks and complete the applicable review
steps for the new candidate. Retain unaffected evidence with its original
inputs and reasons. Advance P only when the evidence and authorization cover
every change through the new commit, including intervening tasks and commits
reached through any merge parent. A confirmed fix can settle its finding
while an uncovered intervening change still blocks advancing P. The earlier
P cannot close a task that requires that later fix.

Report scans, ordinary tests, gates, review rounds, findings and challenge
decisions, corrective commits, report locations and remaining work. A required
failure or missing evidence leaves readiness unverified for the affected scope.
Before reporting, record which changes the evidence covers, whether the task can
be closed and whether publication has been confirmed. Use
[Close Task](../TA-WF-Main-close-task/SKILL.md) to close or publish only the work
the engineer selected.

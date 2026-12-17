---
name: TA-WF-Main-verify-master
description: Verify delivered work on local master with full English scans, ordinary tests, required gates and challenged independent review, with up to two scoped corrective passes.
---

# Verify the delivered change on master

Apply the [result contract](../../references/workflow-contract.md). The main
session coordinates the selected assessment directly in the primary checkout on
`master`. Identify the delivered changes, approved requirements, requested test
selection and any available plan and task context. Identify uncommitted changes
in files the checks and reviews read.
Preserve unrelated working files and index entries. If task resources are
unavailable, use saved reports and other records or the delivered Git changes.
Report any missing inputs. Use the [subagent policy](../../../AGENTS.md#subagent-assignment-and-model-selection)
for each assignment, including repairs.

Use the
[direct vocabulary addition rules](../../references/workflow-contract.md#vocabulary-only-maintenance)
when adding words. Follow the steps below for the verification already required
by the delivered change. A vocabulary addition alone triggers no scan, check,
review or corrective pass.

## Select the master scope

Identify the exact local master commit and all delivered changes under review.
After a previous push, find the last verified SHA recorded in the archived
plans as the confirmed tip of the destination `refs/heads/master`. Use it as
the review base if it is in the history of the selected master commit. Review
the changes since that base, including commits reached through every merge
parent, merge resolutions and affected interactions. The archive establishes
which commit passed verification. The current remote ref shows what the remote
points to now. If the archived SHA is missing or outside the selected history,
find a base supported by the available records and review the unaccounted
changes from it. If the records cannot establish a base, report what is missing
and which changes the review cannot account for. Run the required checks at their
prescribed scope even when the review covers only part of the history.

## Start source review and collect check results

1. Use [TA-WF-Step-review-code](../TA-WF-Step-review-code/SKILL.md) to select
   the reviews the change requires. Start each review as soon as the session can
   launch a fresh, independent reviewer and give them the baseline, candidate,
   approved requirements, production and test diff, uncommitted changes that
   could affect the assessment, and affected interactions. The tests reviewer
   starts with the scenarios, fixtures and assertions, including existing tests
   that protect changed callers. Supply ordinary test and gate outcomes as they
   arrive. Ask the reviewer which conclusions depend on a failed check, a check
   still due or a result from different inputs. Resolve those questions against
   the commands, inputs and reports from the actual runs.
2. Run the full [English operation](../TA-WF-Step-correct-english/SKILL.md) on
   master for the initial round and after each corrective pass, even when the
   delivered change contains no text the scanner reads. Coordinate early
   reviewers and edits so each assessment has identifiable inputs. Recheck
   any wording or other inputs changed by the operation. After it, use
   [TA-WF-Main-commit-changes](../TA-WF-Main-commit-changes/SKILL.md) to commit
   authorized language and vocabulary edits and the selected repairs on master.
   Preserve unrelated changes and index entries. If a scan error or a required
   language finding remains unresolved, report it as blocking readiness.
3. For the initial round, have `TA-test-runner` run the ordinary tests and
   required gates from `commit --no-coverage --ordinary-only` directly on master
   through [TA-WF-Step-verify-commit](../TA-WF-Step-verify-commit/SKILL.md).
   Use this default even for a prose-only delivery. Narrow the checks only
   when the engineer selected narrower scope. The default ordinary profile
   includes the exhaustive CPU vector suite. The verifier's Python regression
   tests may exercise their isolated coverage fixtures. Master readiness uses ordinary test
   outcomes, gates and source assessment. Keep implementation coverage reports
   with the implementation results. Use the
   [verifier profiles](../../../tools/verify/README.md#completion-verification)
   for command details and
   [decision RD-002](../../references/review-decisions.md#rd-002-uncommitted-changes-during-final-verification)
   to decide whether uncommitted changes in files read by verification affect
   its results.
4. For each round, collect the results of the required checks after the English
   operation and scoped commits. Record the selected commands, the checkout
   and inputs used, the outcomes and report paths. Coordinate with the
   implementer and runner so a result can serve both assignments when it covers
   the same check and inputs. Keep required reproductions or runs under
   different conditions. If an earlier assessment relied on source or results
   that have since changed, give reviewers the updated sources or results.

## Review, challenge and repair

In each round, send reviewer findings and reported check failures along with
the supporting source locations, observations and reports to a fresh independent
`TA-code-reviewer` using
[TA-WF-Step-challenge-findings](../TA-WF-Step-challenge-findings/SKILL.md).
As findings and failures arrive, record the affected changes in the primary
plan and say whether each one blocks a readiness decision. Keep finding IDs,
failed checks and earlier attempts. Name the confirming check or review for
each fix. Record the basis and scope of each dismissal, the engineer's decision
and scope for each deferral, and what remains to be verified. Keep the actual
check outcome even when a reviewer dismisses a finding based on it.
For shared verification, follow the
[task status rules](../../references/workflow-contract.md#task-status-in-the-primary-plan)
to update each affected plan before reporting.

When the required ordinary checks and reviews cover all delivered changes,
proceed to the final performance invocation for the selected scope.
Otherwise, group supported in-scope fixes into at most two corrective passes
using [TA-WF-Step-implement-change](../TA-WF-Step-implement-change/SKILL.md).
Send the implementer the finding IDs, failures, approved behavior and write
scope. Include what any preceding attempt established and what still needs to
be resolved. Work directly on master. For a production repair, follow the
[implementation order](../TA-WF-Step-implement-change/SKILL.md#implement-production-code-before-tests)
within the same corrective pass. Return missing requirements, protected
changes and out-of-scope work for the engineer's decision before dependent work.

After either pass, including the second:

1. Compare the corrected commit and any uncommitted changes in the files used
   by checks and reviews with the inputs from the most recent checks and reviews
   that covered the affected scope. Trace affected callers,
   assertions, fixtures, reference data, targets, shared build inputs and gate
   policy. Reuse earlier results only when their original scope covers the
   conclusion and the differences leave it valid. Record the original inputs
   and scope, the differences that matter and why the conclusion still holds.
   Recover missing review scope from the records or reassess the wider affected
   change, up to the entire delivery as needed.
2. Run the English operation and collect the due ordinary tests and gates on
   the resulting inputs. Repeat failed checks and those affected by the change.
   Match the selection to what changed. An isolated affected case may need
   only its exact selection. A shared fixture can affect its suite. A shared
   build input can affect every consumer. Use
   `commit --no-coverage --ordinary-only` when the required checks cover the full
   profile, including checks the implementer runs in this stage. If a wording correction
   leaves test and gate inputs and conclusions intact, retain those results and
   record why. Review the changed wording and references, run the English
   operation and complete the prescribed recursive Design link and metadata
   audit.
3. Give fresh reviewers the repaired finding IDs, changes since the prior
   assessment and affected interactions. Reopen tests review when protection
   changes, including where the test source stayed the same. Use checks alone
   when all independent assessments still cover the corrected inputs and their
   conclusions remain valid. Follow the
   [review procedure after a correction](../../references/review-common.md#review-after-correction)
   and challenge the new findings and reported failures.

If the remaining passes cannot settle a finding or confirm a result, record
the affected scope and the decision, check or record that still prevents
confirming its readiness.

## Finish the performance phase

When the full commit profile is due, use Verify Commit's final invocation
after all agreed reviews, challenges, corrections and checks pass on the
candidate. If the engineer also selected the milestone scope, finish its
ordinary checks before timing. Prepare the required release artifacts, media,
tools and documented comparison inputs. Run one serial batch on the ready
candidate.
When the verifier reports a valid native slowdown, use
[Respond to native performance failures](../TA-WF-Step-implement-change/SKILL.md#respond-to-native-performance-failures)
to investigate the affected cases with focused ordinary measurements.
If a reference is missing or incompatible, record performance acceptance as
pending for the affected cases. Obtain approval for compatible reference
values before replacing the tracked values. Confirm readiness when the
required comparisons pass on evidence that applies to the candidate.

To reuse performance observations, keep the original report with every case
outcome and identify the new candidate and the actual differences.
Record the original selection, covered checks, artifacts, source and build
dependencies, fixtures, protocol, environment, comparison policy and
references. Repeat the affected checks and reviews. Assess reuse per case,
including when some cases in the original batch were unverified. Evaluate
compatible raw observations again after comparison-only changes. Measure a
case again when its measured inputs changed or its observations are invalid,
missing or insufficient for the current comparison. Retain every outcome
and require a passing verdict for each required case before confirming
performance readiness.

<a id="record-the-verified-cutoff"></a>

## Record the verified master commit

Before recording the master commit as verified, check that the required tests,
gates and applicable performance comparisons passed and that those outcomes, reviews and decisions about findings
cover the exact commit. For each result, compare the inputs it actually used
with the files at that commit, accounting for uncommitted changes in any files
the check or review read. Record relevant differences in source, tests, fixtures,
reference data, build and policy inputs, and why the result still applies.
If a difference can affect a required result, repeat the affected test or
gate or refresh the affected review on inputs that support the selected commit.
Keep the original outcome in the record. When a rerun or updated review is
due, wait for that result before using the check or review to verify the
selected commit.
[Decision RD-002](../../references/review-decisions.md#rd-002-uncommitted-changes-during-final-verification)
allows reuse of results when the uncommitted changes do not affect them.

In each affected primary plan, record the full verified SHA, included changes,
selected verification profile or commands, outcomes, review decisions, report
paths and any limits or findings resolved or explicitly accepted for the scope.
If you used a previous verified SHA confirmed at the destination as the review
base, record that SHA. Recording the verified commit uses the completed
checks and reviews.

Later unrelated commits leave the recorded commit and its results in place.
If a later commit fixes a required issue, refresh affected checks and complete
the reviews the fix and its affected interactions require for the new commit.
Change the recorded verified
SHA only when verification and authorization cover every change through the
new commit, including intervening tasks and commits reached through each merge
parent. A confirmed fix can settle its finding while uncovered intervening
work blocks verification of the later commit. Closing a task that requires
the fix needs a verified commit that includes it.

Report scans, ordinary tests, gates, review rounds, findings and challenge
decisions, corrective commits, report locations and remaining work. Name any
failed required check or missing result or record that blocks readiness for
the affected scope. Before reporting, record which changes
the checks and reviews cover, whether the task can be closed and what blocks
it if it cannot. If the engineer also requested a push, record whether the
selected SHA has been confirmed at the destination. Use
[Close Task](../TA-WF-Main-close-task/SKILL.md) to close or publish only the work
the engineer selected.

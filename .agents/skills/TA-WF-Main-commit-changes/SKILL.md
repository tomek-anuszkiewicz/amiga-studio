---
name: TA-WF-Main-commit-changes
description: Group and commit selected changes, then integrate the task branch into local master by fast-forward when possible or merge otherwise. Also commit scoped changes directly on master.
---

# Commit the selected changes and merge to master

Apply the [result contract](../../references/workflow-contract.md),
[commit preparation criteria](references/commit-preparation.md) and shared
[Git procedure](../TA-WF-Main-close-task/references/local-integration.md#authorization-and-preparation).
Use the selected task checkout and branch, primary checkout, delivered scope,
any plan and available implementation test and coverage results, assessment
and gaps. Selecting this stage authorizes scoped staging, commits and local
integration. A push or cleanup requires separate authorization.

1. Inspect the selected changes and existing commits. Group unfinished work
   into one or more commits with a clear purpose. Keep a behavior change with
   its tests and required documentation. Give independent operations their own
   commits when that helps the reader understand them.
   Do not force a single commit, split mechanically by file or rewrite existing
   history without that authorization. Preserve unrelated files and staged versions.
2. Review `git diff --check` and the selected diff. Stage the selected changes
   and create meaningful commits with English messages. For final-review
   corrections selected for a direct commit on `master`, commit only those
   corrections. Preserve unrelated index entries. When a commit is created or
   replaced in an authorized rewrite, record its full SHA, selected scope, any
   replaced SHA and the finding or check it addresses in the primary plan at
   that point. Keep a successful commit and pending integration visible if
   interrupted. Follow the
   [task status rules](../../references/workflow-contract.md#task-status-in-the-primary-plan)
   to keep the plan current without amending a commit just to put its SHA
   inside it. Include diary changes only when they are already part of the
   selected work or explicitly requested.
3. If the selected work comes from a separate task branch, integrate that branch
   in the primary checkout on local `master` using
   [the Git procedure](../TA-WF-Main-close-task/references/local-integration.md#authorization-and-preparation).
   Fast-forward when possible. Merge if the histories have diverged.
   Do not merge master into the task branch to run tests first, build
   an assembly branch or freeze a source version. Use
   [the merge procedure](../TA-WF-Main-close-task/references/local-integration.md#merge-conflicts)
   to resolve ordinary conflicts within scope. Stop the dependent work if
   a behavior decision is needed or interference makes integration unsafe.
   Reconcile overlapping diary and other text changes within the selected scope.
4. Record the resulting master SHA and outcome in the primary plan after a
   direct commit on `master` or successful task branch integration. If
   integration fails, record the failure and keep integration pending. Return
   the commits created, scope included, applicable implementation test and
   coverage results, evidence locations and remaining gaps. Identify which
   inputs those results describe. The resulting master SHA is the candidate
   for a separately selected Verify Master.
   Report passing tests on master only when there is test evidence for that claim.

Stop with the actual Git outcome or an explained partial failure. English scans
and final readiness assessment belong to the separately selected
[Verify Master](../TA-WF-Main-verify-master/SKILL.md) stage when verifying delivered
work, including integration resolutions. Cleanup and push require their own
authorization.

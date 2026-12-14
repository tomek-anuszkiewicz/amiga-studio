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
integration. Pushing and removing task resources each require separate
authorization.

1. Inspect the selected changes and existing commits. Group unfinished work
   into one or more commits with a clear purpose. Keep a behavior change with
   its tests and required documentation. Give independent operations their own
   commits when that helps the reader understand them.
   Do not force a single commit, split changes solely because they touch
   different files or rewrite existing history without that authorization.
   Preserve unrelated files and staged versions.
2. When full commit verification passed with a refreshed native PGO profile,
   use the [profile installer](../../../tools/verify/README.md#completion-verification)
   in the same checkout before staging. Give it the successful performance
   report for the selected candidate. Include the manifest and compressed
   profile with the verified changes. Check that the selected commit contains
   the exact profile digest recorded in the passing report. If the installer
   rejects the evidence, keep the refresh pending until the affected checks
   pass for the selected candidate.
   Review `git diff --check` and the selected diff. Stage the selected changes
   and create meaningful commits with English messages. For final-review
   corrections selected for a direct commit on `master`, commit only those
   corrections. Preserve unrelated index entries. When a commit is created or
   replaced in an authorized rewrite, record its full SHA, selected scope, any
   replaced SHA and the finding or check it addresses in the primary plan at
   that point. If work is interrupted after a successful commit, keep its SHA
   and any unfinished branch integration visible. Follow the
   [task status rules](../../references/workflow-contract.md#task-status-in-the-primary-plan)
   to keep the plan current without amending a commit just to put its SHA
   inside it. Include diary changes only when they are already part of the
   selected work or explicitly requested.
3. If the selected work comes from a separate task branch, integrate that branch
   in the primary checkout on local `master` using
   [the Git procedure](../TA-WF-Main-close-task/references/local-integration.md#authorization-and-preparation).
   Test the branch histories there to determine whether `master` already
   contains the task branch, can advance directly to its tip, or needs a merge
   commit. Integrate the selected task branch directly. Use
   [the merge procedure](../TA-WF-Main-close-task/references/local-integration.md#merge-conflicts)
   to resolve ordinary conflicts within scope. Stop the dependent work if
   a behavior decision is needed or interference makes integration unsafe.
   Reconcile overlapping diary and other text changes within the selected scope.
4. Record the resulting master SHA and Git outcome in the primary plan after a
   direct commit on `master` or successful task branch integration. If
   integration fails, record the failed command and any task commits already
   created. Say what must be resolved before the branch can be integrated.
   Return the included scope, implementation test and coverage outcomes,
   original inputs, report paths and remaining gaps. To say a passing result
   also applies to the resulting master commit, compare the inputs it used
   with what the check would read on master, including affected callers, merge
   resolutions and uncommitted changes to files the check reads. If you cannot
   establish that the result still holds,
   report the original pass and name the check or record still needed
   on master. The resulting master SHA is the candidate for a separately
   selected Verify Master.

Stop with the actual Git outcome or an explained partial failure. English scans
and final readiness assessment belong to the separately selected
[Verify Master](../TA-WF-Main-verify-master/SKILL.md) stage when verifying delivered
work, including integration resolutions. Removing task resources and pushing
require their own
authorization.

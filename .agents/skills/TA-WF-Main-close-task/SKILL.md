---
name: TA-WF-Main-close-task
description: Close selected tasks through a verified master commit, preserve their records, publish that commit if requested and refresh the project graph after local cleanup.
---

# Close tasks through the verified master commit

Apply the [result contract](../../references/workflow-contract.md). Use the
primary checkout, selected tasks, their plan paths and their existing task or
execution archives under `.agent/task-archives/`. If an existing archive is
unavailable, use the selected task archive there. Closure authorizes the
selected preservation, cleanup and project graph refresh. A request for
closure with publication also authorizes the scoped remote update.

## Confirm closure eligibility

In the primary plan for each task, record the selected tasks, the verified
master commit P by full SHA, and the evidence that covers the selected
work after all corrections. Confirm that P is reachable from local master
and contains each task's integrated commits and required fixes. Required
evidence that is missing, failed or stale stops closure before ending capture
or preserving records. Identify the selected worktrees, branch refs and
completed plan copies, with their ownership and current state. Preserve
later commits and unrelated files, plans and index entries.
[Verified cutoff](../TA-WF-Main-verify-master/SKILL.md#record-the-verified-cutoff)

## End capture for the selected tasks

After confirming closure eligibility and waiting for the selected tasks'
producers to finish, inspect their execution archives for `registration.json`
files. For each open registration, run the [capture stop
command](../../../tools/telemetry/README.md#continue-and-close-an-interval) from
its registered root or continuation thread. Use the observed end of the task's
activity and retain the stop result. Confirm that the saved `end_utc` has a value.
Keep the Receiver and Collector running so they can archive eligible late events.

If the registered thread is unavailable or the stop command fails, record the
task ID, execution ID and reason. Capture closure remains pending for that
execution. Continue preservation and other work whose prerequisites are met.
Record the capture outcome in the task plan before archiving the plan.

## Preserve the records

1. Once the capture outcome is recorded, use
   [TA-WF-Step-collect-task-records](../TA-WF-Step-collect-task-records/SKILL.md)
   to preserve the selected outputs, test and review evidence, and context
   needed after cleanup. Use explicit paths for reports from the shared
   primary checkout and record reports already in the archive. Inspect
   destination paths and copies. Keep sources and earlier successful copies
   if any copy fails. An existing ignored, untracked archive can be used
   without configuring capture for file preservation.
   [Archive decision RD-003](../../references/review-decisions.md#rd-003-prepared-and-unchanged-workflow-environment)
2. For closure with publication, record the intended destination and previous
   verified and confirmed published cutoff. Use the
   [publication procedure](references/local-integration.md#publish-the-selected-verified-commit)
   for the fixed P. Keep the plans and defer cleanup until publication is
   confirmed. For closure alone, proceed to cleanup using the verified P.

## Keep the final plan and clean up selected resources

1. Before removing any active plan copy, reconcile decisions and evidence
   from the working copies. Record final verification, closure progress and,
   when selected, the publication target, P and actual remote outcome.
   Copy the primary plan by exact path using the artifact tool and
   record its actual archive path. Confirm its bytes match and that this
   destination survives cleanup. If earlier content occupies the destination,
   keep it and verify the new copy at the distinct path returned by the tool.
   Save later closure outcomes in the surviving plan and carry them into the
   archived plan before the last active copy is removed. After removal use
   that verified archive copy for remaining status updates. Keep partial
   results where the next session can find them.
   [Task status](../../references/workflow-contract.md#task-status-in-the-primary-plan)
2. Recheck resources immediately before removing them. Verify the worktree
   registration, path, branch, HEAD, contents and ownership, including
   ignored files Git would remove. Preserve changed or reused resources,
   shared worktrees and branches with any commit outside P, even if newer
   local master includes those commits. If the selected checkout is still
   eligible, run `./tools/worktree.ps1 remove <selected-path> -ExpectedBranch
   <full-branch-ref>` from a surviving checkout for a branch worktree.
   Follow the [worktree procedure](references/local-integration.md#worktree-removal)
   and record directory and Git-registration outcomes separately.
3. Delete only an eligible selected merged branch after checking its exact
   tip and current registrations. Before removing each completed plan copy,
   check its ownership and bytes against the selected or reconciled version.
   Keep a later-edited copy for reconciliation. For a tracked plan, check
   the scoped deletion and commit only that authorized removal as local
   housekeeping on current master. Preserve unrelated working bytes and staged
   versions. The housekeeping commit stays beyond P. Record the removal and
   the housekeeping outcome separately so a failed commit can be retried.
4. Refresh only the project graph from the primary checkout on final local
   master with `python tools/graphify/refresh.py --graph project`.
   Record the actual checkout, master SHA including housekeeping, and
   applicable working inputs. This source can be newer than P. Await the
   command result and describe structural freshness and the limits of
   retained document semantics.
   [Graphify refresh](../TA-Graphify-refresh/SKILL.md)

## Resume and report

On retry, start with the surviving plans and archive paths. Reuse completed
copies and confirmed publication. Retry an unresolved publication against
fresh remote state using the same authorized P. Recheck eligibility for
outstanding capture closure, cleanup and graph work. Leave removed resources
removed, retain leftovers after failure and keep shared services running.
A later cleanup or graph failure leaves confirmed publication in place.

Report P, publication when selected, archived plan and evidence locations,
capture closure, branch, plan and worktree outcomes, any housekeeping commit,
and graph source and result. Identify the exact part still pending. This
operation uses existing evidence and ends after the selected closure work.
Integration, tests, reviewer assignments, source repair, diary compaction
and milestone closure require their own selection.

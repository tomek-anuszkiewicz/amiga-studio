---
name: TA-WF-Main-close-task
description: Close selected tasks through a verified master commit, preserve their records, publish that commit if requested and refresh the project graph after local cleanup.
---

# Close tasks through the verified master commit

Apply the [result contract](../../references/workflow-contract.md). Use the
primary checkout, selected tasks, their plan paths and their existing task or
execution archives under `.agent/task-archives/`. If an existing archive is
unavailable, use the selected task archive there. When the engineer asks to
close a task, save the selected records, remove eligible task resources and
refresh the project graph. Publish the verified commit only if the engineer
also requests publication.

## Check the verified commit, evidence and task resources

In each primary plan, record the selected tasks, the full SHA of the
[verified master commit](../TA-WF-Main-verify-master/SKILL.md#record-the-verified-cutoff)
(P) and the evidence that covers the selected work after all corrections.
Confirm that P is reachable from local master and contains each task's
integrated commits and required fixes. Required
evidence must be present, passing and applicable to P before you stop capture
or save records. Identify the selected worktrees, branch refs and
completed plan copies, with their ownership and current state. Preserve
later commits and unrelated files, plans and index entries.

## End capture for the selected tasks

After confirming that the required checks and reviews cover P, wait for the
processes still writing task outputs to finish. Look for `registration.json`
in the execution archives. For each open registration, run the [capture stop
command](../../../tools/telemetry/README.md#continue-and-close-an-interval) from
its registered root or continuation thread. Use the observed end of the task's
activity and retain the stop result. Confirm that the saved `end_utc` has a value.
Keep the Receiver and Collector running so they can archive eligible late events.

If the registered thread is unavailable or the stop command fails, record the
task ID, execution ID and reason. Record that stopping capture is still pending.
Continue preservation and other work whose prerequisites are met.
Record the capture outcome in the task plan before archiving the plan.

## Preserve the records

1. Once the capture outcome is recorded, use
   [TA-WF-Step-collect-task-records](../TA-WF-Step-collect-task-records/SKILL.md)
   to preserve the selected outputs, test and review evidence, and context
   needed after cleanup. Pass the exact path of each selected report from the
   shared primary checkout and record reports already in the archive. Inspect
   destination paths and copies. Keep sources and earlier successful copies
   if any copy fails. Under [archive decision RD-003](../../references/review-decisions.md#rd-003-prepared-and-unchanged-workflow-environment),
   you can preserve files in an existing ignored, untracked archive without
   configuring capture.
2. If the engineer requests publication, record the destination and the last
   verified cutoff confirmed there. If no usable cutoff is available, record
   its absence. Use the
   [publication procedure](references/local-integration.md#publish-the-selected-verified-commit)
   for the fixed P. Record the observed destination SHA and compare it with
   the previous cutoff when one is available. Before pushing, establish
   verification and publication authority for every outgoing commit. Record
   publication as pending if you cannot observe the destination ref or establish
   this coverage. Keep the plans and defer cleanup until publication is confirmed.
   If the engineer asks to close the task locally, proceed to cleanup using the
   verified P.

## Keep the final plan and clean up selected resources

1. Before removing any active plan copy, reconcile decisions and evidence
   from the working copies. Follow the [task status rules](../../references/workflow-contract.md#task-status-in-the-primary-plan)
   to record final verification, completed steps and, when selected, the
   publication target, P and actual remote outcome.
   Copy the primary plan by exact path using the artifact tool and
   record its actual archive path. Confirm its bytes match and that this
   destination survives cleanup. If earlier content occupies the destination,
   keep it and verify the new copy at the distinct path returned by the tool.
   Save the results of later steps in the surviving plan and carry them into the
   archived plan before the last active copy is removed. After removal use
   that verified archive copy for remaining status updates. Keep partial
   results where the next session can find them.
2. Recheck resources immediately before removing them. Verify the worktree
   registration, path, branch, HEAD, contents and ownership, including
   ignored files Git would remove. Preserve changed or reused resources,
   shared worktrees and branches with any commit outside P, even if newer
   local master includes those commits. If the selected checkout is still
   eligible, run `./tools/worktree.ps1 remove <selected-path> -ExpectedBranch
   <full-branch-ref>` from a surviving checkout for a branch worktree.
   Follow the [worktree procedure](references/local-integration.md#worktree-removal)
   and record whether Git removed the worktree registration and whether the
   directory was removed.
3. Delete only an eligible selected merged branch after checking its exact
   tip and current registrations. Before removing each completed plan copy,
   check its ownership and bytes against the selected or reconciled version.
   Keep a later-edited copy for reconciliation. For a tracked plan, check
   the scoped deletion and commit only that authorized removal as local
   housekeeping on current master. Preserve unrelated working bytes and staged
   versions. The housekeeping commit stays beyond P. Record whether the plan
   file was removed and whether the commit succeeded so you can retry a
   failed commit.
4. [Refresh only the project graph](../TA-Graphify-refresh/SKILL.md) from the
   primary checkout on final local master with `python tools/graphify/refresh.py --graph project`.
   Record the actual checkout, master SHA including housekeeping, and
   applicable working inputs. This source can be newer than P. Await the
   command result and report any limits on the freshness of the project code graph.

## Resume and report

On retry, start with the surviving plans and archive paths. Reuse completed
copies and confirmed publication. Retry an unresolved publication against
fresh remote state using the same authorized P. Recheck the prerequisites
before stopping capture, removing resources or refreshing the graph. Leave
removed resources removed, retain leftovers after failure and keep shared
services running.
A later cleanup or graph failure leaves confirmed publication in place.

Report P and, when selected, the publication outcome. Give the archive and
evidence paths and say whether capture stopped. Report what happened to each
branch, plan and worktree, any housekeeping commit and which source the graph
refresh used and what it produced. Identify exactly what remains pending. This operation uses existing evidence and ends after the
requested steps.
Integration, tests, reviewer assignments, source repair, diary compaction
and closing a milestone require their own selection.

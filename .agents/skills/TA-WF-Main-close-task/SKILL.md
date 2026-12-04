---
name: TA-WF-Main-close-task
description: Close selected tasks through a verified master commit, preserve their records, publish that commit if requested and refresh the project graph after local cleanup.
---

# Close tasks through the verified master commit

Apply the [result contract](../../references/workflow-contract.md). Use the
primary checkout, selected tasks, their plan paths and their existing task or
execution archives under `.agent/task-archives/`. If an existing archive is
unavailable, use the selected task archive there. When the engineer asks to
close a task, save the selected records, remove task branches, worktrees and
completed plan copies that pass the cleanup checks, and refresh the project
graph. Push the verified commit to the selected remote `master` only if the
engineer also asks to publish it.

## Identify the verified commit and the resources selected for cleanup

In each primary plan, record the selected tasks, the full SHA of the
[verified master commit](../TA-WF-Main-verify-master/SKILL.md#record-the-verified-master-commit)
and the records of the checks and reviews covering the selected work after all
corrections. Confirm that local `master` history includes that commit and that
its history includes each task's integrated commits and required fixes. Before
stopping capture or saving records, confirm both that the required checks
passed and that the recorded inputs and review scope establish readiness for
the selected commit. Report any missing or inapplicable verification records
and leave the task open.

Identify the selected worktrees, full branch refs and completed plan copies.
Record which task owns each resource, the current branch tip SHA and the
worktree or plan state you will recheck before cleanup. Preserve later commits
and unrelated files, plans and index entries.

## End capture for the selected tasks

After confirming that the required checks and reviews cover the selected commit
on local `master`, wait for the processes still writing task outputs to finish.
Look for `registration.json` in the execution archives. For each open
registration, run the [capture stop
command](../../../tools/telemetry/README.md#continue-and-close-an-interval) from
its registered root or continuation thread. Use the observed end of the task's
activity and retain the stop result. Confirm that the saved `end_utc` has a value.
Keep the Receiver and Collector running so they can archive delayed events
that still match the recorded capture interval and thread selection.

If the registered thread is unavailable or the stop command fails, record the
task ID, execution ID and reason. Record that stopping capture is still pending.
Continue preservation and other work whose prerequisites are met.
Record the capture outcome in the task plan before archiving the plan.

## Preserve the records

1. Once the capture outcome is recorded, use
   [TA-WF-Step-collect-task-records](../TA-WF-Step-collect-task-records/SKILL.md)
   to preserve the selected outputs, records of tests and reviews, and context
   needed after cleanup. Pass the exact path of each selected report from the
   shared primary checkout and record reports already in the archive. Inspect
   destination paths and copies. Keep sources and earlier successful copies
   if any copy fails. Under [archive decision RD-003](../../references/review-decisions.md#rd-003-prepared-and-unchanged-workflow-environment),
   you can preserve files in an existing ignored, untracked archive without
   configuring capture.
2. If the engineer also requests a push, record the destination and the last
   verified commit confirmed as the tip there, or record that the plans do not
   establish one. Follow the
   [procedure for pushing the selected commit](references/local-integration.md#publish-the-selected-verified-commit)
   to check the actual remote ref, verify the scope and authorization of any
   outgoing work, and confirm the remote outcome. Keep the plans and defer
   cleanup until that outcome is confirmed. For a local close, proceed to
   cleanup using the selected verified commit.

## Keep the final plan and clean up selected resources

1. Before removing any active plan copy, reconcile the decisions, results and
   supporting records from the working copies. Confirm that the archive has
   the required outputs and verification records that removal would discard.
   Follow the [task status rules](../../references/workflow-contract.md#task-status-in-the-primary-plan)
   to record the verified master SHA, completed steps and, when the engineer
   requests a push, the target and actual remote outcome.
   Copy the primary plan by exact path using the artifact tool and
   record its actual archive path. Confirm its bytes match and that this
   destination survives cleanup. If earlier content occupies the destination,
   keep it and verify the new copy at the distinct path returned by the tool.
   Save the results of later steps in the surviving plan and carry them into the
   archived plan before the last active copy is removed. After removal use
   that verified archive copy for remaining status updates. Keep partial
   results where the next session can find them.
2. Before removing each worktree or branch, follow the
   [Git cleanup checks](references/local-integration.md#worktree-removal)
   and compare its current state with what you recorded at the start of cleanup.
   Keep any worktree or branch the checks show is in use, changed, outside the
   verified history or of uncertain ownership. Record which check blocked
   removal and the Git registration and directory outcomes for each worktree.
3. Before removing each completed plan copy, check its ownership and bytes
   against the selected or reconciled version. Keep later edits for
   reconciliation. For a tracked copy, follow the Git cleanup procedure to
   commit only the authorized deletion on current `master`. That commit follows
   the verified master commit selected for this task. Record plan deletion and
   commit outcomes separately so an interrupted run can resume the pending step.
4. [Refresh only the project graph](../TA-Graphify-refresh/SKILL.md) from the
   primary checkout on final local master with `python tools/graphify/refresh.py --graph project`.
   Record the actual checkout, master SHA including housekeeping, and
   applicable working inputs. The graph can include local changes beyond the
   verified commit selected for this task. Await the command result and report
   any limits on the freshness of the project code graph.

## Resume and report

On retry, start with the surviving plans and archive paths. Reuse confirmed
copies, the recorded cleanup inputs and any confirmation of the exact remote
tip. If the push outcome is unresolved, retry the same authorized commit against
a fresh remote observation. Recheck the prerequisites for each pending step before stopping
capture, removing resources or refreshing the graph. Continue independent
authorized steps after a failure when they have all required records and
their own prerequisites are met. Preserve leftovers and keep shared services
running. A cleanup or graph failure leaves an earlier remote confirmation
in place.

Report the verified master SHA, archive and verification record paths. Say
whether capture stopped. When the engineer requested a push, report Git's
actual outcome and which SHA you confirmed at the destination, if any. Report
what happened to each branch, plan and worktree, any housekeeping commit and
the inputs and result of the graph refresh. For each pending step, record what
blocked it and where a later attempt can resume. Use the existing verification
records and end the operation after the requested steps.
Integration, tests, reviewer assignments, source repair, diary compaction
and closing a milestone require their own selection.

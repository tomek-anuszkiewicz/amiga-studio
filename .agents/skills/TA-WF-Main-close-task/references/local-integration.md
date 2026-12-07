# Selected Git operations

## Choose the task checkout

Use the checkout and branch selected by the user or the existing plan. Inspect
current branches, worktrees and uncommitted changes before editing or merging.
Preserve unrelated files and staged content. Use the existing worktree script
for provisioning; do not duplicate its asset-copying behavior in instructions.

## Authorization and preparation

Run ordinary Git commands for the selected commit, merge or synchronization.
The user chooses the included branches, changes and checks. To integrate the task
branch, run the ancestry checks and merge from the primary checkout on `master`.
Test `git merge-base --is-ancestor <task-branch> master` first. Exit zero means
local `master` already includes the task branch, so record that outcome.
If the check exits with 1, run `git merge-base --is-ancestor master <task-branch>`.
Exit zero means local `master` can advance directly to the task branch tip.
Use `git merge --ff-only <task-branch>`. Exit 1 from both checks means the
histories have diverged. Use `git merge --no-ff <task-branch>`. If either check
fails with another exit code, report the error and leave branch integration
unfinished.

A push requires the engineer's authorization, such as a request to close and
publish. If unrelated work prevents the operation, keep the selected target,
working files and index in place and report the obstacle. Resolve assigned
conflicts under this procedure and report unresolved decisions or failed
commands. If the task has a primary plan, record the Git and check outcomes there.

When the user asks to merge local master into a task branch, run
`git merge master` in that task worktree. This ordinary operation is not a
prerequisite for implementation, review or delivery.

## Merge conflicts

Confirm the parent commits of the merge in progress and the assigned conflict paths. Read the common
ancestor, both versions and affected approved requirements. Resolve the combined
intended behavior while preserving unrelated index entries. Use the
[internal migration contract](../../../references/internal-migrations.md) for
callers of changed APIs or schemas. Follow the
[specification authority rules](../../../references/spec-compliance.md) if
requirements conflict. Documentation resolutions retain unique reasoning under
[document ownership](../../../references/information-hierarchy.md) and the
[prose criteria](../../../references/narrative-criteria.md).

Check the selected resolutions and complete the authorized merge only after
resolving its conflicts. Stop if you need a decision about behavior or
interference makes the work unsafe. Do not assume approval. Report the
verification that ran and identify any intermediate merge the checks did not cover.
A clean textual resolution establishes only that the conflicting text has
been reconciled. Claims about agreement in documents without conflicts or
across the combined change require checks or reviews covering that scope.

## Publish the selected verified commit

1. Use the full SHA of the verified master commit selected for the push.
   Confirm it is still in local `master` history. Identify the intended remote
   and its push URL for `refs/heads/master`. For a named remote, use
   `git remote get-url --push --all <remote>`. If it lists several URLs, select
   a single destination explicitly. Use that push URL for both reading and
   updating the ref, since the fetch URL may differ. Keep credentials out of
   the plan and report.
2. Read and record the remote tip with
   `git ls-remote --exit-code --refs <push-url> refs/heads/master`.
   If the archived plans identify a previously verified commit confirmed at
   that destination, record whether the observed remote tip matches it,
   includes it, precedes it or has diverged from it. Obtain the observed tip's
   commit and ancestry from the push URL if needed. For example, fetch the ref
   without a destination refspec and check that the observed SHA is available
   locally. Preserve local branches and use the SHA observed at the push URL
   for this comparison.
   A missing ref, unavailable history or failed observation blocks the remote
   update until the required Git information is available.
3. If the remote tip equals the selected verified SHA, record the observation
   and the verification results that cover the selected commit. Resolve any uncertainty about what an
   earlier attempt sent before recording this as the last verified commit
   confirmed at the destination. Once confirmed, proceed with the selected
   branch, worktree and plan removal steps in Close Task. If the
   remote is ahead of the selected commit or the histories have diverged,
   leave the remote ref in place and report the relationship. To push from a
   different tip, require exit zero from
   `git merge-base --is-ancestor <observed-remote-sha> <verified-master-sha>`.
   Inspect every commit in `git rev-list <observed-remote-sha>..<verified-master-sha>`
   and the combined file changes in `git diff <observed-remote-sha> <verified-master-sha>`.
   Include commits reached through every merge parent. If the remote was reset
   to an earlier commit, the push can include more commits than last expected.
   Withhold the push and identify any outgoing work that lacks verification or
   the engineer's authorization to send it.
4. Just before pushing, confirm that the selected commit remains in local
   `master` history and read the actual remote ref again. If the remote SHA
   changed, repeat the ancestry, scope and authority checks from the new tip.
   Use the fixed SHA in a normal non-forced update such as
   `git -c core.abbrev=no push --porcelain --no-follow-tags --recurse-submodules=no
   <push-url> <verified-master-sha>:refs/heads/master`.
   The fixed refspec still names the selected commit if local `master` advances.
   The read and push are separate operations. A normal push can succeed from
   an earlier remote tip if another writer rewinds the remote after the read.
   If such rewinds are possible, coordinate a quiet interval for the update.
5. Record what Git reported and read the actual destination ref again. When Git
   identifies the update's starting SHA, compare it with the inspected remote
   tip. If the starting SHA differs or is unclear, determine whether that could
   change the outgoing range. If it could, check that range before confirming
   the update.
   Confirm the update when the remote tip equals the selected verified SHA and
   verification and push authorization cover the outgoing commits. The same
   observation can resolve an interrupted acknowledgement. Record separately
   whether this session performed a push and whether it observed the commit
   at the remote tip.

   Keep any rejection or failed observation in the plan. If the result is
   uncertain, keep the plans and retry the same authorized commit against a
   fresh observation. Seeing a later remote tip that contains the selected
   commit still leaves the exact update unconfirmed. Keep the last confirmed
   verified commit as the review base. If the selected commit was already
   confirmed as the exact remote tip before a later advance, retain that
   confirmation and record the later tip separately.

## Worktree removal

Use [Close Task](../SKILL.md) to preserve selected outputs and confirm resource
ownership before removal. Immediately before removing a worktree, recheck its
registered path, branch and HEAD, uncommitted changes and ignored files Git would
remove. Keep the worktree if its checkout changed since inspection, is shared
or belongs to later work. For a branch worktree, check that its branch tip is
in the verified commit's history using the ancestry check below. Coordinate
with other writers when a worktree or branch can change during removal. From a surviving
checkout, use
`./tools/worktree/worktree.ps1 remove <selected-path> -ExpectedBranch <full-branch-ref>`
for a branch worktree. Record whether Git removed its registration and whether
the directory was removed. Leave any leftovers from a failed Git removal in
place and report them.

Before deleting a selected local branch, recheck its full ref. Keep the branch
if any worktree has it checked out, or if its current tip SHA differs from the
exact tip SHA recorded when selecting resources for removal. Also keep it if
the tip is outside the history of the verified local master commit selected
for this task, even if a newer commit on local `master` includes it. Check with
`git merge-base --is-ancestor <branch-tip-sha> <verified-master-sha>`. Exit zero
confirms inclusion in that history. Exit 1 means the tip is outside it. Report
an inspection error and preserve the branch if Git cannot determine ancestry.

Compare the task's recorded branch assignment with the current worktree
registrations and plans for later work. Keep the branch if another task now
uses the name, even at the same tip. A matching SHA confirms which commit the
ref points to. If the records leave ownership unclear, keep the branch and
report what is missing or conflicts in the task's branch assignment.

Before a tracked plan deletion, check the working and staged plan versions.
Keep independently changed versions for reconciliation. After checking the
scoped deletion, use a path-limited housekeeping commit such as
`git commit --only -m "<English housekeeping message>" -- <selected-plan-path>`.
Check that unrelated staged versions and working files survive.

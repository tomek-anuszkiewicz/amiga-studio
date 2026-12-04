# Selected Git operations

## Choose the task checkout

Use the checkout and branch selected by the user or the existing plan. Inspect
current branches, worktrees and pending changes before editing or merging.
Preserve unrelated files and staged content. Use the existing worktree script
for provisioning; do not duplicate its asset-copying behavior in instructions.

## Authorization and preparation

Run ordinary Git commands for the selected commit, merge or synchronization.
The user chooses the included branches, changes and checks. When integrating a
task branch into local master, check ancestry with
`git merge-base --is-ancestor master <task-branch>`. If master is an ancestor of
the task branch, use `git merge --ff-only <task-branch>`. If the task branch is
already an ancestor of master, report that its commits are already included.
For diverged histories, use `git merge --no-ff <task-branch>`. If Git returns an
unexpected error, report the inspection failure and stop before forced
integration. Push only with authorization for publication, including an explicit
request to close and publish. Do not stash, reset, discard unrelated changes or
invent a different target. Resolve assigned conflicts under this procedure and report
unresolved decisions or failed commands. Record the actual Git and check
outcomes in the primary plan where applicable.

When the user asks to merge local master into a task branch, run
`git merge master` in that task worktree. This ordinary operation is not a
prerequisite for implementation, review or delivery.

## Merge conflicts

Confirm the pending merge parents and assigned conflict paths. Read the common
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
verification that ran and any intermediate merge that remains unverified.
A clean textual resolution establishes only that the conflicting text has
been reconciled. Claims about agreement in documents without conflicts or
across the combined change require evidence that covers that scope.

## Publish the selected verified commit

1. Use the full verified master SHA P and scope authorized for publication.
   Confirm P is still reachable from local master. Identify the intended
   remote and the URL it pushes to for `refs/heads/master`. For a
   named remote use `git remote get-url --push --all <remote>`. Its fetch
   URL can differ. Select a single destination explicitly if the remote
   lists several. Use that same endpoint for both observations and the
   update. Keep credentials out of the plan and report.
2. Read the destination ref with
   `git ls-remote --exit-code --refs <push-url> refs/heads/master` and call
   the observed SHA R. Record R. If a previous confirmed cutoff is available
   for that destination, record how R relates to it. Obtain R's commit and
   ancestry from that endpoint if needed,
   without overwriting a local branch or relying on a tracking ref. For
   example, fetch the ref without a destination refspec and verify that the
   object at R is available. A missing ref, unavailable history or failed
   observation leaves publication pending.
3. If R equals P, record confirmed presence and the evidence that applies.
   Check any still-uncertain scope from an earlier attempt before confirming
   the publication cutoff. If the remote is ahead of P or divergent, leave it
   in place and report how it relates to P. Otherwise require R to be an ancestor of P
   using `git merge-base --is-ancestor R P`. Inspect every commit in
   `git rev-list R..P` and the integrated difference in `git diff R P`.
   Include commits reached through every merge parent. A rewind can put
   more commits in the outgoing range. Withhold the push if any outgoing
   work lacks verification or publication authority, and identify it.
4. Recheck local ancestry and the actual remote ref just before pushing.
   If R changes, restart the ancestry, scope and authority checks using
   the new observation. Use the fixed SHA in a normal non-forced update
   such as `git -c core.abbrev=no push --porcelain --no-follow-tags
   --recurse-submodules=no <push-url> <full-SHA-of-P>:refs/heads/master`.
   A local master advance leaves that refspec fixed. The separate remote
   read and push are not an atomic lease on the inspected R. If competing
   rewinds are possible, coordinate a quiet interval for the update.
5. Record the actual push outcome and reread the actual destination ref
   after the attempt. Compare the update's starting SHA with the inspected R
   when Git reports it unambiguously. A different or uncertain starting point that
   may change the outgoing scope remains pending until that scope is
   evaluated. To confirm publication, observe the remote at P and establish
   that the outgoing scope is covered. An interrupted acknowledgement can
   be resolved by a fresh observation at P with this evidence. Record
   confirmed presence separately from a push performed in this session.
   Preserve a rejection or failed observation as evidence. When the result
   is uncertain, keep the plans and retry the same authorized P against
   fresh remote state. Finding P only as an ancestor of a later remote tip leaves the exact update
   unconfirmed and the cutoff unchanged.
   If a recorded exact publication is followed by a later remote advance,
   keep P as the confirmed cutoff and record the new observation separately.

## Worktree removal

Use [Close Task](../SKILL.md) to preserve selected outputs and confirm resource
ownership before removal. Recheck the registered path, branch and HEAD, dirty
and ignored contents, and later use. Coordinate with other writers when a
resource can change during cleanup. Use the existing `tools/worktree.ps1`
from a surviving checkout, passing the exact registered path and expected
branch ref for a branch worktree. Record Git registration and physical
directory outcomes separately. Never force removal or recursively delete
leftovers after a failed Git operation.

Before deleting a selected branch, confirm that no worktree has it checked out,
that its tip still matches the commit you inspected before cleanup and that the
commit is an ancestor of P. A moved or reused branch survives. Before a tracked
plan deletion, check the working and staged plan versions. Keep independently
changed versions for reconciliation. Use a path-limited housekeeping commit
such as `git commit
--only -m "<English housekeeping message>" -- <selected-plan-path>` after
checking the scoped deletion. Check that unrelated staged versions and
working files survive.

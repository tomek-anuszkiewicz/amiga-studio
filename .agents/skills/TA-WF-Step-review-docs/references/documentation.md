# Specifications, documentation and governance

## Compare requirements, implementation and sources

Check that affected behavior and tests satisfy approved requirements. When a
requirement changes, compare its previous wording with the proposed wording and
check the recorded user decision for approval of that exact change. Identify
any changed requirement whose approval you cannot establish.

Trace the documentation's claims to the approved requirements, implementation,
tests and sources. Compare affected hardware behavior with the relevant manuals
or authoritative observations. Inspect relevant registers, timing phases,
ownership, public contracts and shared interactions. Check that the prose
preserves requirements, source-confirmed hardware knowledge, unique reasoning
and its provenance. Distinguish documented reasons from inferences. Apply the
[documentation criteria](../../../references/documentation-criteria.md).

Use the [specification compliance guidance](../../../references/spec-compliance.md).
Distinguish unmet requirements, approved changes awaiting implementation,
compatible knowledge gaps, unsupported claims and conflicts with approved
specifications. For a conflict, identify the behavior, code, specification and
relevant parts of each source. When a source confirms behavior the owning
specification leaves unexplained, identify the missing behavior and supporting
source even when the code makes the behavior clear. Say whether a proposed
correction changes a requirement or updates its description. State whether a
conflict, valuable knowledge gap, missing implementation or required check
result blocks readiness.

Use the Design audit in the review procedure to inspect links and metadata.
For other required audits, use the supplied results and report what they
covered. Leave reruns to the operation that owns the audit.

Check the reviewed documents, supporting artifacts and report for private host
details under the [host hardware privacy rule](../../../../AGENTS.md#host-hardware-privacy).
Report each disclosure by field or artifact location and describe the omission
or redaction needed without quoting the private value.

## Read from the intended reader's perspective

Apply the [shared prose and narrative criteria](../../../references/narrative-criteria.md)
for the document's purpose.

## Follow changed procedures through their callers

Trace a realistic invocation of the selected operation. Identify what starts
it, who authorizes it, which scope and inputs it uses, the required records
and results, and how it reports them under the
[result contract](../../../references/workflow-contract.md). Check what
happens on failure and where the operation stops. Look for duplicate readers,
contradictory transitions, unreachable steps and examples or active callers
that still invoke a retired mechanism.

Use the [rules on document and instruction ownership](../../../references/information-hierarchy.md)
to check that each requirement, criterion and procedure has one authoritative
home, that the procedure draws its rules from those sources and that consumer
links resolve. If instructions, roles, skills or verification change, check
that the author identified the affected review criteria and updated the
instructions that lead reviewers to them. Determine where a script or function
implements a documented rule by tracing the actual code in the selected mode.
When the root instructions are shortened, check that linked references still
allow selective reading. Check whether reviewers actually receive fresh
context and only their own assignments and criteria.

For selected Git and documentation changes, assess the intended combined
result and check changed Markdown for unresolved merge conflicts. For
[task status](../../../references/workflow-contract.md#task-status-in-the-primary-plan)
and [task closure or publication](../../TA-WF-Main-close-task/SKILL.md), check
the primary plan or surviving archive copy for open blockers, the verified
master commit and paths to the checks and reviews that cover that commit. For
requested publication, check the destination ref and observed SHA in the
plan. For removal, check what happened to each selected branch, worktree and
plan copy. Verify that unfinished plans and useful outputs were preserved
before an authorized worktree removal. Follow the review sequence the engineer
selected, if any. Transition matrices, fixed review lists, separate publication
records, sealed candidates and other supplementary lifecycle records are optional.

For graph work, check the selected project or reference root, read-only
queries and any worktree copy of an existing graph. When the engineer selects
Close Task, check that the main session refreshes the project graph on final
local master after the selected branch, worktree and plan removal steps.
Check that building or refreshing a reference graph had separate authorization.
Identify the source checkout and root, the commit when recorded, which working
inputs and ignore settings the refresh used, and whether the source matches
any verified and published commit. Report missing source records and check the
relevant definitions in source. An older graph may contain documents. A
successful current refresh excludes them. Check that installation preserves
the repository-owned skill.

Check language, portable paths and resolving links. Apply the
[shared vault criteria](../../../references/vault-metadata.md) to relevant
metadata and links. Check which diary, roadmap or milestone obligations the
selected change triggers. [Update Docs](../../TA-WF-Step-update-docs/SKILL.md#organizing-pending-roadmap-work)
orders unfinished roadmap work. [Close Milestone](../../TA-WF-Main-close-milestone/SKILL.md#roadmap-removal-criteria)
removes the selected completed roadmap item after the required milestone
checks pass. Apply those criteria in this review and check that the change
retains unrelated and historical material.

Report needed additions and repairs. If changed criteria, sources or results
affect another review area, describe the effect for the main session, which
handles any further assignments. Assess applicable shared criteria within
this lane. The user selects any follow-up edits, indexing, other audits or
verification.

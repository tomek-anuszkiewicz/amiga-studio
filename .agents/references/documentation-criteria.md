# Documentation and governance criteria

## Prose and narrative

Check that prose is clear, that each claim appears with its supporting material
and that revisions preserve the reasoning. Use the shared
[prose and narrative criteria](narrative-criteria.md), within the assigned document
scope. Use the article-specific progression for articles, not as a template for
specifications, plans or procedures. Link/metadata audits retain their narrower
scope; diary preparation and compaction have their own criteria.

For diary changes, apply the [history criteria](../skills/TA-WF-Step-compact-diary/SKILL.md#history-criteria).
Check that the account describes the work performed and identifies the recorded
checks or observations that cover the selected committed changes. Keep the
status of uncommitted edits and commits, and instructions for continuing the
task, in the task plans. When a historical result was limited or unavailable,
state which claim it left open.

## Documentation Value

Preserve descriptions of hardware behavior confirmed by authoritative sources.
They define a contract independent of the implementation, even when the behavior
is easy to read from code. Also preserve knowledge that would take substantial
work to recover or explain, including established intent, decisions,
consequential trade-offs, findings from external sources and non-obvious
constraints.

For other implementation descriptions, ask whether the reader can establish the
fact quickly and directly from code. If so, omit it unless it adds independent
value. Remove straightforward code narration, consolidate duplicates at their
owner, and retain valuable details in text that also describes code. Missing
entity descriptions alone are not defects. There is no size target or deletion quota.

Approved requirements retain intended behavior independently of current code.
Before deleting potentially unique knowledge, inspect relevant decisions, history,
tests or sources. Keep enough to explain the intent and show what supports it.
Say which reasons the records give and which you infer. Leave unknown reasons
unknown.

### Hardware Explanations and Sources

The owning specification explains hardware behavior with links to relevant
sections of manuals or other source books or to authoritative observations.
Scoped review compares affected behavior with those sources. If sources confirm behavior that the owning
specification leaves unexplained, the specification needs a compatible explanation
even when the code makes the behavior obvious.
In a report-only review, identify the missing behavior, the supporting source
and whether the gap blocks readiness for the selected changes. The user
selects any subsequent documentation update.

Check hardware correctness against manuals or authoritative observations.
Distinguish what the sources establish from choices made in the emulator model,
assumptions and questions the sources leave open. Use the
[specification compliance rules](spec-compliance.md) to report conflicts. Identify
the behavior, code, specification and the relevant parts of each source.
Never remove a requirement to match incorrect code. Preserve source books, imported references,
conversion prompts and generated artifacts. This editorial policy applies to project-authored explanations,
not rewriting their sources or executable instructions.

## Mermaid diagrams

Use a period instead of a literal semicolon in Mermaid sequence message
labels. When adding or editing a Mermaid diagram, use
[ta-render-mermaid](../skills/ta-render-mermaid/SKILL.md) and inspect the PNG
to confirm that the complete diagram renders. The skill uses the Mermaid
renderer from the installed VS Code Markdown preview.

## Select the complete intended scope

Identify the baseline, selected paths and hunks, new files and proposed groups
of changes. Checks can still read files in the working checkout after you stage
selected changes. If the results depend on unrelated working files, say which
results are still needed to verify the staged candidate. For integrated work,
identify the delivered commit range and any selected working changes, including
merge resolutions. Review the complete intended result in the selected checkout.
If you cannot identify a baseline, relevant working version or merge result,
report which part of the comparison it prevents. For previously verified or
published work, use the primary plan or its surviving archive copy to locate
the recorded commit, check and review results and any observed remote ref.
A frozen baseline copy or separate publication record is unnecessary.
Use `--no-renames` when selecting paths to expose both endpoints.
For an initial commit inspect the intended candidate without assuming HEAD exists.

Collect `tracked_paths` from Design frontmatter. Normalize slash paths and match an
exact file or directory boundary: `crates/agnus` does not match `crates/agnus_extra`.
Select every intersecting specification, including non-crate paths, deleted/renamed
owners and explicitly changed Design documents. Report invalid mappings and
unmapped changed crate code; resolve ownership from relevant domain references,
never an invented association or a whole-vault audit to hide missing scope.
Workspace/dependency changes select affected manifests and General Architecture.

Changed requirements also select their affected implementation and tests when those
files have no diff. Rules/tooling changes without Design mappings select directly
affected instructions and consumers, not every hardware subsystem. Editorial
changes alone do not require implementation changes.

## Assess meaning and authority

Check that behavior and tests satisfy the intended requirements. Also check that
the intended prose retains source-supported behavior and valuable knowledge.
Inspect relevant registers, timing phases, ownership, public contracts and shared
interactions. Extend scope only for a concrete dependency, and record why. When
a requirement changes, inspect its previous wording and check the recorded
user decision for approval of that exact change. State which requirement lacks
approval if you cannot establish it from the decision.

Classify findings as unmet requirements, approved changes awaiting implementation,
compatible knowledge gaps, unsupported claims or genuine specification conflicts.
Do not legitimize divergence, invent reasons for past decisions or remove
independent hardware requirements. Leave accurate documents and dates in place.
Update metadata when a correction changes what the document says about the system
or what readers must do. Omit synchronization hashes, periodic stamps and dates
added only to record a review. Design specifications have no line-count ceiling.

Keep the review within the selected scope, including when the engineer asks to
close a roadmap item or milestone. When the engineer explicitly selects a review
of a whole stage, assess the modified subsystems and their interactions across
it, including unchanged code. Static semantic checks establish only what they
are configured to compare. Reuse a broader audit where its inspected version,
requirements and results cover the current scope. Record the original inputs
and explain why the result still holds despite the differences. If a conflict,
valuable knowledge gap, missing implementation or required check result blocks
readiness, identify it in the finding.

## Instructions and procedures

Use [instruction ownership](information-hierarchy.md). Each requirement,
criterion and procedure has one authoritative home with resolving consumer links.
Trace a realistic invocation of the affected procedure. Identify who authorizes
it and confirm that its rules come from the sources that own them. Check which
scope and inputs it uses, which records or results it requires, what happens
on failure and where it stops. Look for duplicate readers, contradictory transitions,
unreachable steps and examples that still direct readers to retired mechanisms.
When [reporting task status](workflow-contract.md#task-status-in-the-primary-plan)
or [closing and publishing a task](../skills/TA-WF-Main-close-task/SKILL.md), check
that the primary plan or its surviving archive copy records open blockers, the
verified master commit and paths to the checks and reviews that cover it. For
requested publication, check the destination ref and observed SHA recorded in
the plan. For removal, check what happened to each selected branch, worktree
and plan copy.
Shortening the root instructions preserves selective reading only if the linked
references do not introduce a compulsory reading chain. Check runtime isolation
from actual behavior. Review labels and filenames cannot establish it.

For changes to instructions, roles, skills or verification, the author identifies
the affected review criteria and updates the instructions that lead reviewers
to them. A documentation reviewer reports issues that belong to another review.
The session that assigned the review handles any further assignments. Assess
which part of a script or function owns a documented rule by tracing what the
code does, including the selected mode in a script that handles several operations.

For selected Git/documentation changes, assess the intended combined result,
including conflict-free changed Markdown. Preserve unfinished plans and useful
outputs before an authorized worktree removal. Use the plan for task status
and publication confirmation. The work requires no separate publication control
record, sealed candidate or fixed sequence of reviews.

For graph work, check the selected project or reference root, read-only queries
and any worktree copy of an existing graph. When the user selects Close Task,
check that the main session refreshes the project graph on final local master
after the selected branch, worktree and plan removal steps. Check that building
or refreshing a reference graph was selected separately. Check the source
checkout and root, the commit when recorded, which working inputs and ignore
settings the refresh used, and whether the source matches any verified and
published commit.
Report missing source records and check the relevant definitions in source. An
older graph may contain documents. A successful current refresh excludes them.
Preserve the repository-owned skill on installation. Relevant vault metadata
and links use the
[shared vault reference](vault-metadata.md).
Check language, portable paths, resolving links and actually triggered diary,
roadmap and milestone obligations.
[TA-WF-Step-update-docs](../skills/TA-WF-Step-update-docs/SKILL.md#organizing-pending-roadmap-work)
orders unfinished roadmap work.
[TA-WF-Main-close-milestone](../skills/TA-WF-Main-close-milestone/SKILL.md#roadmap-removal-criteria)
removes the selected completed roadmap item after the required milestone checks pass.
Assess their criteria without launching either operation. Retain unrelated and
historical material.

Report findings only. A recommendation to enrich, repair, index or verify is not
authorization to perform that operation. Shared criteria can be assessed within
one assigned documentation lane without launching several audit skills.

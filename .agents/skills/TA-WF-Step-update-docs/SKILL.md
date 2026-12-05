---
name: TA-WF-Step-update-docs
description: Assess documentation needs, author or restructure selected documents, reconcile them with approved requirements and implementation, and organize unfinished roadmap work.
---

# Update the selected documentation

Apply [the result contract](../../references/workflow-contract.md).
Use the shared [rules for ownership of documents and instructions](../../references/information-hierarchy.md)
to determine where the selected material belongs. The main session can assign
an assessment or update independently of implementation. Give
[TA-doc-updater](../../../.codex/agents/TA-doc-updater.toml) the requested outcome,
exact candidate, selected documents or code changes, the requirements that
govern them,
available sources and results, any findings and the permitted files to edit.
When organizing unfinished roadmap work, use the user's priorities and known
dependencies.
Return `blocked` if the document target is missing or ambiguous.

1. Read [Documentation Value](../../references/documentation-criteria.md#documentation-value),
   [specification compliance guidance](../../references/spec-compliance.md) and supplied findings.
   Apply the shared [prose and narrative criteria](../../references/narrative-criteria.md)
   for the selected document's genre. Use the
   [intended reader's perspective](../../references/narrative-criteria.md#read-the-text-as-its-intended-reader)
   when drafting.
   Apply the [history criteria](../TA-WF-Step-compact-diary/SKILL.md#history-criteria)
   when writing the diary. Describe work performed and actual results from
   the selected committed scope. Keep instructions for continuing a task and
   working-tree status in its plan. Reading the criteria alone gives no
   authority to compact the diary or add an entry.
   For descriptions of replaced APIs, schemas or formats, apply the
   [internal migration contract](../../references/internal-migrations.md).
   Reader-facing docs explain the project and its entry points. Keep operating
   procedures with their tools or skills and update their consumers when they move.
   For selected code changes, use Design `tracked_paths` and relevant links
   between source and documents to identify affected documentation. Assess
   whether changed behavior, contracts or valuable knowledge call for updates.
   Keep any edits within the assigned write scope. Report gaps in document
   ownership and needed updates outside that scope.
2. Author or reconcile only assigned documents. For an article or substantial
   restructuring, read the complete document and trace the argument.
   Before using source material or generated results, apply the
   [host hardware privacy rule](../../../AGENTS.md#host-hardware-privacy).
   Omit or redact private host details from documents, supporting artifacts and
   reports. Identify issues outside the write scope by field or artifact location.
   Apply the shared [Mermaid diagram criteria](../../references/documentation-criteria.md#mermaid-diagrams)
   to new or edited Mermaid diagrams.
   Preserve source-backed hardware explanations, independent requirements,
   where the information came from and reasons specific to each decision. Do not document a contradiction as accepted behavior.
   Omit straightforward code narration unless it adds independent value. Missing
   entity descriptions alone are not defects, and specifications need not narrate
   every implementation detail. Preserve source-confirmed hardware facts even
   when they are easy to read from code. Documenting a feature does not authorize it.
3. If the assignment includes organizing unfinished roadmap work, apply the
   criteria below.
   Consolidate and order unfinished work. Keep completed items in place.
   Report any missing records or check results the user would need to decide which
   items to close in a later milestone operation.
4. Whenever you edit a document with a metadata header, check every field
   against the revised content and its schema. For Design notes, apply the
   [vault schema](../../references/vault-metadata.md). When an edit changes what
   the note says about the system, its requirements or what readers must do,
   set `updated` to the date of that edit. When correcting a stale date, use Git
   to find the latest edit of that kind. Check that the title,
   aliases, tags, category, subsystem, status, related links and tracked paths
   still describe the note. Correct the fields that need it and preserve the
   original creation date. Leave `updated` unchanged after a review or an edit
   that only fixes typos, formatting, link text or other presentation details.
   Follow the separate [reference book schema](../../../tools/bootstrap/book-to-markdown/reference-book-metadata.md)
   and its approval requirement before editing source notes. Preserve approved
   intent, neighboring structure and links to implementation. Keep gaps as
   brief factual caveats linked to the owning [roadmap](../../../ROADMAP.md).
   Reuse shared specification owners and update General Architecture dependencies
   when crate relationships change.
5. Reread the final text as its intended reader would. Check claims against the
   sources and compare the diff with the original. Correct issues within the
   assignment and report the specific facts or results you could not verify.
   Check that the edit retains mechanisms, caveats, formulas, timing tables,
   diagrams and useful links, including any content moved to the reference that
   owns it. After roadmap edits, run
   `python tools/skills/check_roadmap.py`. Report any required full vault checks
   that still need to run.

Stop after the assigned assessment or document changes. Leave integration to
the selected delivery operation.

<a id="organizing-pending-roadmap-work"></a>

## Organizing unfinished roadmap work

[ROADMAP.md](../../../ROADMAP.md) lists unfinished work in priority order,
including work in progress. History belongs in the diary and Git. Use the records and verification results to
determine whether the work is complete. Close a milestone only when the engineer selects that operation.

Read the assigned sections, user priorities and known dependencies. Distinguish
unfinished requirements from descriptions, methods and history. Keep an item
open when the records and results do not establish that its work is finished. Group
related objectives and remove duplicate wording while retaining distinct
requirements, records that show which acceptance criteria were met, failure
handling and open decisions. Describe near-term work concretely and keep
distant work concise. Store detailed execution plans under `.agent/tasks/`.

Order by user priorities and actual dependencies. For hardware work, account for
bus/clocks, DMA, display, peripherals and firmware dependencies; preparatory
conversion may precede implementation. Update affected numbering and references.
Organization alone does not authorize deleting items as completed.

The roadmap check verifies that the root roadmap exists and contains no
completed `[x]` task checkboxes. Inspect affected numbering and references
separately. Use the records to establish whether work is finished or whether
the selected milestone has met its conditions for closing.

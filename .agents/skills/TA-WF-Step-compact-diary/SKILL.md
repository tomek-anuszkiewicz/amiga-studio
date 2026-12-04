---
name: TA-WF-Step-compact-diary
description: Consolidate selected completed work into thematic diary chapters. Preserve what earlier sources and checks established and what they left open.
---

# Compact the selected settled history

Apply [the result contract](../../references/workflow-contract.md).
Use the shared [rules for ownership of history and documents](../../references/information-hierarchy.md).
The main session assigns the selected diary sections to
[TA-doc-updater](../../../.codex/agents/TA-doc-updater.toml) when the user
requests compaction or [Close Milestone](../TA-WF-Main-close-milestone/SKILL.md)
reaches its diary step. Supply the selected history, available task records and
write scope. Read [when the milestone procedure updates the diary](../../../Obsidian/Amiga/Design/Verification/Testing%20Strategy%20and%20Quality%20Assurance.md#roadmap-and-milestone-completion).

1. Record the current line and byte counts. Read the affected changelog entries,
   the chapters that cover their topics, and the relevant Git history and task
   records. Use those records to establish what work finished.
2. Move decisions that changed requirements or how the work was done, along
   with the mechanisms and references to their supporting records, into the
   chapters that cover those topics. Add the next numbered chapter before the
   changelog when no existing chapter covers the completed work. Preserve what
   the records establish and what they leave open. Identify the original runs
   that support the historical results. Report compaction checks with the
   compaction result. Keep instructions for continuing a task in its plan.
3. Remove each source entry only after preserving information unique to it.
   Leave routine change details in Git. Do not create a second archive in prose
   or infer reasons the records do not establish.
4. Reread the revised chapters for clarity in the same assignment. Check the
   diff and incoming heading links. Keep the final unnumbered
   `Rolling Changelog`, then run
   `python .agents/skills/TA-WF-Step-compact-diary/scripts/check_diary.py`.
5. Report the chapters you changed, the checks and other records you
   preserved, the counts and the results of the checks you ran.

Stop after compaction. Ordinary commits do not require changelog entries. Do not
create a commit or run a milestone suite. Use the records of past work to confirm
that a task or milestone was closed.

## History criteria

Apply these criteria when authoring an entry as well as when compacting history.
Record performed work, its reason, outcome and actual checks. For code changes,
use the selected committed scope as the source of the historical account. Link
relevant commits where useful. Completed investigations may retain their observed
results and limitations. State what was implemented and which checks passed.
Describe the task as closed only when the record shows that it was.
Record the status of uncommitted edits and commits, and instructions for
continuing a task, in its plan. The diary covers completed work.

Keep distinct completed engineering stages identifiable. Extend their existing
chapter or add the next numbered chapter immediately before the final, unnumbered
`## Rolling Changelog`. Consolidate related SDLC, harness and environment history
into a coherent account rather than one digest per maintenance change.

Preserve date ranges, stable task IDs, closing commits where available, problems,
affected components, mechanisms, decisions, alternatives, hardware findings,
historical verification and remaining limits. Read Git and roadmap history to
find the checks that ran and the work approved for removal. A removed or
renumbered roadmap item alone establishes neither. Say what verification
confirmed, what scope the user chose to close and what limits remain. Report
artifact acceptance only when the records identify the produced artifacts and
show that the user or acceptance procedure accepted them.

Retain concrete observations from completed work even when a wider roadmap stage
is still open. Continuing that work belongs to the active plan and roadmap.
Keep completed work in the changelog until it fits in a chapter. Move anything
unique from the settled work into that chapter, then remove the changelog entry
to avoid repeating the account. The changelog may be empty after compaction.

Leave temporary debug output, minor formatting or wording fixes, routine
documentation and merge details, and compaction statistics in Git. Extract
unique knowledge before deleting an entry. Its prior existence does not
establish permanent value. Use a dated Historical Digest only when completed
work has lasting value and no suitable chapter covers it. Reconsider that
placement next time. Reserve Milestone Digest for documented
cases where the records show that a milestone was closed. Preserve useful
incoming links when headings move.

Report the chapters changed, the important decisions and supporting records
preserved, the changes in line and byte counts, and the checks actually run. The structure
and chronology checks establish format and timestamp order. Use the task or
milestone records to support claims about completed work. Identify required checks
that still await a run or result and attribute historical results to the runs
that produced them.

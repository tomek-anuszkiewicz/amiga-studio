---
name: TA-WF-Step-optimize-english-vocabulary
description: Assess repository English vocabulary and apply validated removals during a corrective scan or as a standalone operation. Support report-only assessment.
---

# Optimize the English vocabulary

Apply the [result contract](../../references/workflow-contract.md) and the
[validated removal rule](../../references/workflow-contract.md#validated-vocabulary-removals).
The main session uses this procedure during a due corrective English scan
or when the engineer selects vocabulary optimization. In standalone work,
start with the full report and contextual assessment from
[TA-WF-Step-correct-english](../TA-WF-Step-correct-english/SKILL.md).
For report-only work, give the contextual findings, candidate entries and
what the scan and inspection could establish. For corrective work, use the
procedure below within the same language operation.

## Validate and apply removals

Use the current full report after any text or vocabulary edits. A report
with no entries flagged for removal needs no validation. For each flagged entry,
find where it is declared, check whether it applies to a particular file, and
look for uses of the word and other exceptions that already cover it. Prefer
an exception for a specific file when that covers all uses. When the word needs
a repository-wide exception, use the appropriate word list. Explain why each
retained entry is needed or why its removal needs further assessment.

1. Write a disposable JSON array under `.agent/tmp/` containing the exact `entry`
   objects you propose to remove. Run the validator on the entire batch. It
   writes a scan report and leaves the vocabulary files untouched.

   ```text
   python tools/verify/verify.py check english removals <proposal.json>
   ```

   Open the report printed by the command. Require `complete: true`,
   `validation.accepted: true` and `validation.entries` matching the proposal.
   Exit status 1 can accompany acceptance when the same unresolved occurrences
   remain. If entries mask one another, use the affected occurrences
   to narrow the batch. Retain the narrower
   sufficient allowance and prefer configured source order among equally suitable
   declarations. Keep groups whose support you cannot establish. Validate the
   resulting batch together. Apply it only after the validator returns a
   complete report that accepts it.
2. Immediately before editing, compare current discovery and input bytes with the
   validated report. Use the scanner's repository discovery rules and the report's
   input digests. Revalidate after a change, including a file newly included in
   the scan or an edit to an approved declaration. Apply just the accepted entries
   to the current bytes. For word lists, retain inline comments on their own lines and
   preserve the indentation and line endings of surviving text. For exact-file
   allowances, remove the specified array elements and only the punctuation
   needed to keep the JSON valid. Preserve other entries, formatting and the Git
   index. Check each destination immediately before replacing it. If an edit is
   interrupted or an input changes during application, record the actual edits
   and rerun validation using the current checkout before continuing.
3. Run one full check on the edited repository and compare the unknown words
   and source occurrences with the validated outcome, accounting for line
   shifts. Report which entries you removed, kept or will assess later, and
   which findings remain open. If the results differ, investigate, report the
   edits you made and say that the post-edit scan has yet to confirm the
   accepted outcome. This
   comparison ends the batch within the language operation.
   Leave the edits unstaged.

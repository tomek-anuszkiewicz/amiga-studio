---
name: TA-WF-Step-review-docs
description: Review how selected changes or a delivery stage affect specifications, documented knowledge, instructions, and Design links and metadata.
---

# Review documentation and instructions

The main session assigns the documentation review to
[TA-doc-reviewer](../../../.codex/agents/TA-doc-reviewer.toml) in a fresh context
under the [independent review contract](../../references/review-common.md).
Give the reviewer the exact baseline and candidate, the selected scope, the
relevant requirements and the available evidence. When preparing a batch,
also show which changes are proposed for each commit.

For milestone sign-off, apply the [milestone completion criteria](../../../Obsidian/Amiga/Design/Verification/Testing%20Strategy%20and%20Quality%20Assurance.md#roadmap-and-milestone-completion)
to the scope the engineer selected. Reuse earlier assessments where their
evidence matches the work under review and record what that evidence covers.

1. Read the relevant requirements. Check the candidate against the
   [documentation review criteria](references/documentation.md) and report
   where it falls short.
2. Independently inspect the candidate and the interactions it affects. Follow
   the [rules for selecting the review scope](../../references/documentation-criteria.md#select-the-complete-intended-scope).
   Find the Design specifications that own the changed paths by matching their
   `tracked_paths` entries on exact file or directory boundaries. Include
   explicitly changed requirements, selected new files, the old and new paths
   of renames, and the original paths of deletions. When the engineer selects
   a whole stage, inspect the entire stage and its interactions, including
   affected documents and code that did not change.
3. If the assignment includes Design documentation, run the full recursive
   audit of Design links and metadata headers.

   ```powershell
   python .agents/skills/TA-WF-Step-review-docs/scripts/audit_vault.py --vault-links --frontmatter
   ```

   Use the [vault schema and review criteria](../../references/vault-metadata.md)
   to check that each link helps the reader understand the note's context and
   that the metadata describes the note. Check empty tag and link lists as well.
   The canonical frontmatter check still applies to the full Amiga vault,
   including ignored local
   Reference books. Reuse its current results where they cover
   the same work. Report the measured counts, broken paths, metadata findings
   and any evidence gaps.
4. Report your verdict for the assigned scope in text and JSON under the
   [result contract](../../references/workflow-contract.md). Include the
   paths and inputs you inspected, actionable findings, actual evidence and
   limits. Flag issues that affect another review area for the main session.
   Approve only after completing the assessment and obtaining the required
   evidence.

The reviewer stops after reporting findings. Repairs, including changes to
source-book metadata, and any further review or verification profile require
a separate assignment.

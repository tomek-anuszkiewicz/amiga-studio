---
name: TA-WF-Step-review-behavior
description: Review behavior, specification compliance and affected interactions in a scoped change or a selected whole-stage semantic assessment.
---

# Assess the behavior lane

Apply [the result contract](../../references/workflow-contract.md) and
[independent review contract](../../references/review-common.md).
The main session assigns the `behavior` review to `TA-code-reviewer` and supplies
the exact baseline and candidate, assigned scope, relevant requirements and
available sources or check results. When preparing a batch, it also supplies
the proposed grouping of changes.

1. Check input identities and fresh reviewer context. Read only
   [this lane's criteria](references/behavior.md) plus relevant requirements.
   For Rust changes, assess execution semantics against the shared
   [Rust best practices](../../references/rust-best-practices.md). For GUI changes,
   apply [egui best practices](../../references/egui-best-practices.md) and
   [GUI criteria](../../references/gui-criteria.md) to interactions, retained
   inspection state, responsiveness, framebuffer scaling and what screen captures
   or other observations show.
   Apply the shared [specification compliance guidance](../../references/spec-compliance.md)
   to requirement conflicts and approved behavior changes.
2. Independently inspect the selected candidate and affected interactions.
   Record findings that can be acted on and any sources or results missing from
   the assessment. Leave repairs to the operation that owns them.
   Select affected specifications through Design `tracked_paths`, explicit
   requirement changes and the exact path-boundary rules in the shared
   [documentation criteria](../../references/documentation-criteria.md#select-the-complete-intended-scope).
   Include both rename/delete endpoints and selected new files. When reviewing
   a candidate from the index, base the assessment on the selected staged contents.
   If a result depends on unrelated working files, report which conclusion
   still needs a result for the staged candidate.
   Trace changed requirements into all affected callers and tests, including
   unchanged ones. Compare approved behavior and tests against requirements
   and what the relevant sources establish. Approved requirements remain in
   force regardless of how the current code behaves.
   Report unmet requirements, unsupported claims and specification conflicts.

   For a selected whole-stage assessment, establish the full scope and its
   interactions, including unchanged code. This applies to an assigned
   minor-roadmap stage, major-milestone stage or parity assessment of an entire
   subsystem. If the assignment omits the stage scope, report the missing input.
   Reuse the full workspace static result when its source, specifications,
   checker and settings still cover the current candidate. If the result is
   missing or those inputs changed in a way that could affect it, run
   `python tools/skills/audit_semantic_sync.py --semantic-sync`. In either case,
   compare behavior, timing, ownership and interactions across the stage with
   the approved specifications. Trace supported actions and state changes to
   their observable consequences. Attribute observed behavior to the run that
   produced it.
   Identify gaps in the docs or in the sources and observations behind them for
   the documentation reviewer. Record any overlap with a scoped compliance
   assessment.
3. In text and JSON, report the verdict for the assigned scope, the paths and
   inputs inspected, findings, observations and limits. Identify issues
   that affect other review lanes without delegating them.

Stop after the assigned assessment. Do not select another lane, dispatch reviewers,
edit source/tests/documents, start a verification profile or treat findings as
repair authorization. Retain earlier observations and results that still
apply under the common contract. Approve only after completing the assessment.

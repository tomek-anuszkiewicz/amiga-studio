---
name: TA-WF-Step-review-architecture
description: Review architecture, authoritative definitions, visibility and complete internal migrations in one candidate.
---

# Assess the architecture lane

Apply [the result contract](../../references/workflow-contract.md) and
[independent review contract](../../references/review-common.md).
A `TA-code-reviewer` performs the `architecture` review. The main session
supplies the exact baseline and candidate, assigned scope, relevant requirements
and available sources or check results. For batch preparation, it also
supplies the proposed grouping of changes.

1. Confirm the exact inputs and that the reviewer has a fresh context. Read only
   the [architecture review criteria](references/architecture.md) and the relevant requirements.
   For Rust changes, assess the shared [Rust best practices](../../references/rust-best-practices.md).
   For GUI changes, also assess [egui best practices](../../references/egui-best-practices.md),
   focusing on ownership, data preparation, allocation and host/core boundaries.
   When an API, schema or format is replaced, check that the migration covers
   all consumers and necessary documentation under the shared
   [internal migration contract](../../references/internal-migrations.md).
   Use the shared [prose criteria](../../references/narrative-criteria.md) when
   assessing necessary architecture documentation, within this lane's scope.
2. Independently inspect the selected candidate and affected interactions.
   For each finding, name the affected component or interface and identify
   the code and requirement that support the claim. If a necessary source or
   result is missing, report which part of the assessment it prevents. Leave
   repairs to a separate assignment.
3. In text and JSON, report the verdict for the assigned scope, the paths and
   inputs inspected, findings, observations and limits. Identify issues
   that affect another review lane without delegating them.

Stop after the assigned assessment. Do not select another lane, dispatch reviewers,
edit source/tests/documents, start a verification profile or treat findings as
repair authorization. Retain earlier observations and results when they still apply under the
common contract.
Approve only when the assigned assessment is complete.

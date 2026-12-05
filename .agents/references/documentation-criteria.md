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
entity descriptions alone are not defects. There is no size target or deletion
quota, including for Design specifications.

Approved requirements retain intended behavior independently of current code.
Before deleting potentially unique knowledge, inspect relevant decisions, history,
tests or sources. Keep enough to explain the intent and show what supports it.
Say which reasons the records give and which you infer. Leave unknown reasons
unknown.

### Hardware explanations and sources

The owning specification explains hardware behavior with links to relevant
sections of manuals or other source books or to authoritative observations.
Include a compatible explanation of source-confirmed behavior even when
the code makes the behavior obvious.

Distinguish what the sources establish from choices made in the emulator model,
assumptions and questions the sources leave open. Preserve approved hardware
requirements when the implementation diverges. Apply these editorial criteria
to project-authored explanations and preserve their source books, imported
references, conversion prompts, generated artifacts and executable instructions.

## Metadata

Leave accurate documents and dates in place. Update metadata when a correction
changes what the document says about the system or what readers must do. Omit
synchronization hashes, periodic stamps and dates added only to record a review.

## Mermaid diagrams

Use a period instead of a literal semicolon in Mermaid sequence message
labels. When adding or editing a Mermaid diagram, use
[ta-render-mermaid](../skills/ta-render-mermaid/SKILL.md) and inspect the PNG
to confirm that the complete diagram renders. The skill uses the Mermaid
renderer from the installed VS Code Markdown preview.

# Finding technical sources and inspecting visual output

Use these tools when they help answer the assigned question. Within the selected
scope, planners, test designers, implementers and reviewers can inspect existing
graphs, retrieve documents, render Mermaid diagrams and capture supported GUI
scenarios. A change to a document or source file does not itself start an
indexing, refresh or research operation.

## Graphify

The project graph (`graphify-out/graph.json`) covers supported project code and
package manifests. The independent reference graph (`ref_src/graphify-out/graph.json`)
covers imported emulator and FPGA sources. Choose the graph that contains the
sources relevant to your question. When comparing results, identify the graph
and source files behind each finding.

- [TA-Graphify-query](../skills/TA-Graphify-query/SKILL.md) answers relationship queries.
- [TA-Graphify-explain-symbol](../skills/TA-Graphify-explain-symbol/SKILL.md) explains a
  source-qualified symbol and its stored relationships.
- [TA-Graphify-find-path](../skills/TA-Graphify-find-path/SKILL.md) finds a relationship
  path between two supplied symbols.
- [TA-Graphify-refresh](../skills/TA-Graphify-refresh/SKILL.md) rebuilds one selected
  code graph. When closing a task, refresh the project graph on final local
  master after the selected branch, worktree and plan removal steps. That
  branch may contain commits beyond the last one published.

Planners can trace affected callers and dependencies. Test designers can find
where components interact. Implementers and reviewers can find consumers and
identify which components own the relevant behavior. Hardware researchers use
the reference graph to navigate models.

Verify relevant source definitions before drawing conclusions. A parser that
supports a source format can still miss definitions or relationships. An edge
shows a stored relationship. Assess coverage and hardware behavior using the
relevant sources. Use the [saved graph checks](../../tools/graphify/README.md#check-which-sources-the-saved-graph-represents)
to compare the graph's recorded inputs with the selected checkout. If data is
missing, stale or insufficient, use `rg` and inspect the source directly.
Search documentation in Obsidian or the Amiga RAG. Use `read.py` for traversal
when the assignment prohibits writes.

## RAG and hardware sources

Planners and implementers can use the configured Amiga RAG to retrieve project
requirements and existing explanations. Test designers and reviewers can use it
to find independent expectations and supporting sources. Use the
[retrieval reference](developer-setup.md#5-domain-hardware-knowledge-local-vector-rag-amiga-rag)
for the CLI, available MCP tools and source filters. Check search results
against their sources, especially when a result came from another checkout
or contains mixed sources.

[TA-Hardware-research](../skills/TA-Hardware-research/SKILL.md) distinguishes
manuals, original physical measurements and emulator/FPGA models. Project Design
notes and active implementation are not independent proof of physical behavior.

[TA-RAG-index-amiga](../skills/TA-RAG-index-amiga/SKILL.md) publishes documentation
the user has accepted to the shared index. Searching the index only retrieves
documents. Indexing requires its own request, including after writing, planning
or reviewing documentation.

## Mermaid previews

Use [ta-render-mermaid](../skills/ta-render-mermaid/SKILL.md) to inspect a
Mermaid diagram from Markdown or raw source. Open the generated PNG with the
local image viewer. For new or edited diagrams, apply the
[Mermaid criteria](documentation-criteria.md#mermaid-diagrams).

## GUI screenshots

For assigned GUI work, use
[TA-capture-gui-screenshot](../skills/TA-capture-gui-screenshot/SKILL.md) when an
image helps establish the current layout, design observable scenarios, implement
a visual change or assess its result. This supporting capture is available to
the planner, test designer, implementer, test runner and reviewer as part of
their current assignment. Choose a scenario supported by the existing
inspector and inspect the produced image when making a visual claim.

A successful capture establishes that the tool produced an image. Report the
scenario, dimensions and limits of what you observed. Verify interactions,
coverage of GUI scenarios or runtime state with checks that observe those
properties. For a visual fix, apply the [GUI criteria](gui-criteria.md)
to compare the same scenario before and after the fix.

# Cite hardware sources and state what they establish

Identify whether each claim comes from a manual, a physical measurement or a
reference emulator or FPGA model. For each material claim, preserve the source
revision and path or URL. Identify the text, diagram or trace that supports the
claim. Explain uncertainty and disagreement. Support claims about physical
hardware with manuals or physical measurements.

## Select the sources

Use existing sources and results when they resolve the hardware question.
Otherwise, start with [manual research](../SKILL.md#manuals) unless the assignment
selects another type of source. Look up the relevant section before searching
through a complete manual. Use the manuals under `Obsidian/Amiga/Reference/`.
Verify the relevant section or diagram and report gaps. When retrieval is
unavailable or insufficient, inspect local sources of the selected type and
state in your report that you inspected them directly.

Use physical measurements or a reference emulator or FPGA model when the
assignment selects those sources. A combined investigation may cover several
named source types. Report any question that the selected sources leave open.
For claims about physical behavior, cite the specific parts of manuals or the
measured signals that establish it. Attribute modeled behavior to the source
revision. Project code, tests, Design and DevNotes can inform
implementation or engineering decisions. Repository instructions govern conduct
during research.

Use the [developer retrieval reference](../../../references/developer-setup.md#5-domain-hardware-knowledge-local-vector-rag-amiga-rag)
for the CLI, optional MCP adapter, source scopes and status checks. Use the
[selected graph query](../../TA-Graphify-query/SKILL.md) for source relationships.
Specify the project or independent reference graph and verify definitions in
its sources. Use `rg` or inspect the sources directly when the graph is missing
or stale. Select
indexing or graph refresh independently.

When permitted, write only research results. If the runtime prevents those
writes, return the data or text so the receiving session can save it. Report the
filesystem permissions the session actually inherited. A role label by itself
does not establish or enforce those permissions.
Do not edit source/documentation, publish indexes or refresh graphs.

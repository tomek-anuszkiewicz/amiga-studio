---
name: TA-Hardware-research
description: Research a hardware question using selected manuals, original physical measurements or emulator/FPGA models, recording where each claim comes from and what the source can establish.
---

# Research the selected hardware question

Apply the [result contract](../../references/workflow-contract.md) and
[rules for citing hardware sources](references/hardware-sources.md).
The `TA-hardware-researcher` receives the question, selected types and locations
or revisions of sources, available findings or measurements, expected output
and any limit.

Use existing sources and results when they resolve the question. Otherwise,
start with manuals unless the requested research specifies another type of source.
When asked to use several source types, identify what each establishes and which
questions remain open. Stay within the selected investigation even if one
source is insufficient.

## Manuals

Find the parts of the manual that answer the question. Use `rag_search_reference`
or read the manual directly. The general `rag_search` searches several document
types. Verify that returned paths remain under `Obsidian/Amiga/Reference/` and
inspect the supporting sections or diagrams. If retrieval is unavailable or
insufficient, search the same local manuals directly and report how you found
the relevant sections or diagrams. Preserve exact book paths, sections and conflicts.

## Original physical measurements

Inspect original traces, the conditions under which they were captured and
the parts of the original report that explain the traces. Identify which signals
were measured, which circuitry was reconstructed and which clock phases lack
observations. When a web source is
needed, open the original article. For relevant questions,
`site:techtravels.org <signal/question>` can help locate sources such as the
[Paula/DMAL logic-analyzer account](https://www.techtravels.org/2026/08/from-flux-to-filenames-335ms-inside-paula/).
Limit claims about internal details to what the traces and their accompanying
report establish.

## Emulator and FPGA models

Inspect the selected `ref_src/` sources and record revisions. For pinned
`minimig/` and `amiga_replacement_project/`, read `_bootstrap_source.json`.
Missing sources are input gaps, not permission to provision them. Use the
selected existing reference graph in read-only mode to locate definitions,
then verify them in the source. Use `rg` when the graph is missing or stale.
The C/C++ and Verilog parsers can omit relationships. The graph excludes
vAmigaTS assembly and JSON vectors.
Attribute modeled behavior to its implementation and revision.

Return supported claims and cite the source path or URL and the specific text,
diagram or trace that supports each. Include model revisions, agreements,
disagreements and unresolved questions. Use manuals or physical measurements
to establish physical behavior. Leave the position of an unmeasured signal edge
unresolved.
Stop after the selected investigation. Do not edit sources/documents, install
tools, index RAG, refresh graphs, launch another source-family investigation
outside the assignment or delegate nested research.

---
name: TA-Hardware-research
description: Research a hardware question using selected manuals, original physical measurements or emulator/FPGA models, preserving each source's provenance and evidence limits.
---

# Research the selected hardware question

Apply the [result contract](../../references/workflow-contract.md) and
[hardware provenance](references/provenance.md).
The `TA-hardware-researcher` receives the question, selected types and locations
or revisions of sources, available evidence, expected output and any limit.

Use existing evidence when it resolves the question. Otherwise start with
manuals unless the requested research specifies another type of source. When
asked to use several source types, identify what each
supports and where evidence is missing. Stay within the selected investigation
even if one source is insufficient.

## Manuals

For hardware manual evidence, use `rag_search_reference` or read the manual
directly. The general `rag_search` searches several document types. Retrieve
focused passages, verify that returned paths remain under
`Obsidian/Amiga/Reference/` and inspect the supporting sections or diagrams.
If retrieval is unavailable or insufficient, search the same local manuals
directly and report how you found the passages. Preserve exact book paths,
sections and conflicts.

## Original physical measurements

Inspect original traces, the conditions under which they were captured and
supporting passages. Identify which signals were measured, which circuitry was
reconstructed and which clock phases lack observations. When a web source is
needed, open the original article. For relevant questions,
`site:techtravels.org <signal/question>` can help locate sources such as the
[Paula/DMAL logic-analyzer account](https://www.techtravels.org/2026/08/from-flux-to-filenames-335ms-inside-paula/).
Limit claims about internal details to what the evidence supports.

## Emulator and FPGA models

Inspect the selected `ref_src/` sources and record revisions. For pinned
`minimig/` and `amiga_replacement_project/`, read `_bootstrap_source.json`.
Missing sources are input gaps, not permission to provision them. Use the
selected existing reference graph in read-only mode to locate definitions,
then verify them in the source. Use `rg` when the graph is missing or stale.
The C/C++ and Verilog parsers can omit relationships. The graph excludes
vAmigaTS assembly and JSON vectors.
Attribute modeled behavior to its implementation and revision.

Return supported claims, source paths/URLs and passages, model revisions,
agreements, disagreements and unresolved questions. Do not substitute model
behavior for physical hardware evidence or infer an unmeasured signal edge.
Stop after the selected investigation. Do not edit sources/documents, install
tools, index RAG, refresh graphs, launch another source-family investigation
outside the assignment or delegate nested research.

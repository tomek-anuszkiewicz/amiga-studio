---
name: TA-Graphify-extract-semantics
description: Extract and apply semantics for the selected project documents through the current host agent and existing graph tools.
---

# Extract the selected project semantics

The main session performs this operation on the project graph. Confirm what
prompted the extraction, which project sources and versions it covers, and
which outputs the caller authorized. Use the
[result contract](../../references/workflow-contract.md) to report the outcome.
Reference graphs are ineligible.

1. Follow the [procedure to prepare, extract and apply fragments](references/procedure.md).
   Read the extraction schema only for the selected pending sources.
2. The main session uses only this public skill to extract fragments directly
   from the source evidence, within the selected scope and any supplied limit.
3. Apply the fragments with the existing tool and inspect what it accepted.
   Report which sources the operation covered, what the evidence says about
   cache use and fragment origins, which files the tool generated and any
   limits on how current the semantic data is.

Stop after applying the extracted fragments or identifying what blocks the work. Do not install a backend,
switch corpora, rewrite source documents or begin RAG indexing.

---
name: TA-Graphify-explain-symbol
description: Explain one source-qualified symbol using an explicitly selected existing graph and relevant definitions.
---

# Explain the selected graph symbol

The main session or an assigned specialist explains one symbol. The caller
must supply the graph file and identify the symbol by its source. Report the
outcome under the [result contract](../../references/workflow-contract.md).

1. Read [graph provenance](../TA-Graphify-query/references/query.md) and confirm
   which graph and symbol the caller selected. Report missing data or ambiguity
   within that operation.
2. Run `python tools/graphify/read.py explain "<symbol>" --graph <graph-file>`.
   Check the symbol's source definitions to interpret the relationships stored
   in the graph.
3. Explain the symbol and describe the relationships that support the
   explanation. Identify the graph and sources used. Report any limits due
   to stale data or parser omissions.

Stop after explaining the symbol. Do not switch between the project and
reference graphs, run another graph read operation, refresh a graph or write
graph or query state.

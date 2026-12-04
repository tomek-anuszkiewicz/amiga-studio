---
name: TA-Graphify-find-path
description: Find a relationship path between two supplied symbols in one explicitly selected existing graph.
---

# Find the selected relationship path

The main session or assigned specialist needs the selected project or reference
graph file and the starting and ending symbols, each identified by its source. Use the
[result contract](../../references/workflow-contract.md) to report the outcome.

1. Read [how to choose and read a graph](../TA-Graphify-query/references/query.md).
   Confirm the requested graph and the identities of both symbols. If any input
   is missing or ambiguous, report which input needs clarification. Ask the
   caller for the graph file or a symbol label or ID that identifies its source,
   as needed, and wait for the answer.
2. Once you confirm the graph and both symbols, run
   `python tools/graphify/read.py path "<start>" "<end>" --graph <graph-file>`.
   Inspect the returned path and relevant definitions. Keep track of where each
   relationship came from.
3. Return the path or report that a completed search between the confirmed
   symbols found none. Identify the graph and symbols and state what limited
   the search.

Stop after the path search. Keep the selected graph untouched. Do not switch
graphs or read operations, refresh data, install tools or assign research.

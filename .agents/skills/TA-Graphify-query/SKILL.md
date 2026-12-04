---
name: TA-Graphify-query
description: Query relationships in one explicitly selected existing project or reference graph without changing it.
---

# Query the selected graph

The main session or assigned specialist needs the explicit graph file, the
query and its scope. Identify the source root, recorded build inputs and any
differences from the working files that matter to the query.
Report the outcome under the [result contract](../../references/workflow-contract.md).

1. Read [how to choose and read a graph](references/query.md). Confirm
   that the selected graph exists. If it is missing, report the missing file.
   Use direct source inspection for the assigned question when it can answer it.
2. When the graph exists, run
   `python tools/graphify/read.py query "<query>" --graph <graph-file>`.
   Inspect which entities the graph returned and where their relationships came
   from. Read the relevant source definitions before making claims beyond what
   the graph helps you locate.
3. Identify the graph and sources used. Return the query, relevant entities
   and relationships, and the command output that supports the findings. Explain
   what you could not check because data was out of date, cut short or missed by
   the parser.

Stop after the query. Do not select path/explain, refresh, install tools or
write feedback, vocabulary, query logs or graph data.

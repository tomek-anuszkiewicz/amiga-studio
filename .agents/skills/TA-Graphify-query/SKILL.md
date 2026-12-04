---
name: TA-Graphify-query
description: Query relationships in one explicitly selected existing project or reference graph without changing it.
---

# Query the selected graph

The main session or assigned specialist needs the explicit graph file, the
query and its scope. Include the source snapshot and its freshness when known.
Report the outcome under the [result contract](../../references/workflow-contract.md).

1. Read [graph provenance and query mechanics](references/query.md). Confirm
   that the selected graph exists. If data is missing, report the resulting
   limit and stop before any refresh.
2. Run `python tools/graphify/read.py query "<query>" --graph <graph-file>`.
   Inspect which entities the graph returned and where their relationships came
   from. Read the relevant source definitions before making claims beyond what
   the graph helps you locate.
3. Identify the graph and sources used. Return the query, relevant entities
   and relationships, and evidence from the command. Explain what stale or
   truncated data or parser omissions prevented you from checking.

Stop after the query. Do not select path/explain, refresh/extract, install tools or
write feedback, vocabulary, query logs or graph data.

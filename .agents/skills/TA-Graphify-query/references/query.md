# Choose and read a graph

Choose the project or reference graph with `--graph`. The project graph is `graphify-out/graph.json`
under the repository and covers project source and package manifests. Search
documentation in Obsidian or the Amiga RAG. The reference graph is `ref_src/graphify-out/graph.json`
under the imported sources, and its paths resolve inside `ref_src/`. To compare
results, select an operation for each graph and identify the source of each
result. Keep the graph data separate.

For ambiguous symbols, use labels or IDs that identify their source and confirm
their definitions. `read.py` resolves relative graph paths from the checkout
that contains the script. To read a graph from another checkout, pass an
absolute graph path or select that checkout with `--root`. Use graph
relationships to locate the relevant source definitions. Support claims about
physical hardware with manuals or physical measurements.
Check [which sources the saved graph represents](../../../../tools/graphify/README.md#check-which-sources-the-saved-graph-represents).
Report missing, stale or truncated data and relationships the parser omitted.
The parser supports imported C/C++ and Verilog and may omit some relationships.
vAmigaTS assembly and JSON vectors are excluded.

Use the repository `tools/graphify/read.py` adapter. Its native traversal suppresses
bytecode, query logging and the pinned raw CLI's query-stamp writer in-process.
The installed package remains unchanged. Raw CLI reads can write
`cache/last_query_stamp` and are unsuitable for this read-only operation.

The caller invokes the skill for the selected operation, query, path or explain.
The adapter runs it with `--graph <file>`. If native traversal fails, record the
failure. You may inspect labels and links directly in the same graph JSON.
Stay with the selected graph and report the traversal failure even if the
direct read succeeds.

When asked to limit a query to a directory, the existing
`tools/graphify/query.py "<query>" --graph <project|reference> --scope <directory>`
keeps nodes and links from that directory in a disposable view under
`.agent/tmp/`, then queries that view. It also writes a temporary view when
you omit `--scope`. The stored graphs stay intact.
Use `read.py` when writes are prohibited. Never refresh, install,
reflect, or write feedback/vocabulary as part of a graph read.

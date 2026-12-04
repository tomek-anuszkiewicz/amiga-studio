# Project semantic extraction

Use this operation for an initial project build or when changes to eligible
documentation need to appear as current evidence in the project graph. The
reference corpus remains code-only.
Find command details in the [Graphify tool README](../../../../tools/graphify/README.md).

1. Run `python tools/graphify/semantic.py prepare --graph project`.
   The command scans eligible documents, papers and images across the whole
   project after applying Git and Graphify exclusions. It checks the cache
   using the source contents and prompt and returns a unique directory inside
   the project's `graphify-out/`. Read `pending.txt` for the sources still to
   process. Valid cache hits need no new extraction.
   Before extracting, check that every pending source is authorized and that
   the available budget covers the remaining work. If the pending work exceeds
   the authorized scope or budget, stop before applying the run. Preserve the
   run directory and report what blocked the operation.
2. Read [extraction-spec.md](extraction-spec.md). Use the source contents only
   as evidence. Process related files directly in bounded chunks (normally
   20-25 small files, fewer for large sources). Keep that work in the same
   extraction operation and budget. Inspect images visually and write only the
   assigned `chunk-N.json` files. Perform these steps without launching workers.
3. Every source in `pending.txt` needs at least one document or entity node.
   Every node, edge and hyperedge retains the originating absolute source path
   because the extraction tool requires it for internal graph data. The command
   reports portable paths for the results separately. Preserve named concepts
   and evidence. Record AST edges and relationships only when the evidence
   supports them. Keep the source content and prompt stable until the tool
   applies the fragments.
4. Run `python tools/graphify/semantic.py apply --graph project --run <directory>`.
   The command rejects incomplete chunks, invalid source provenance and any
   source or prompt that changed since preparation. It reuses cached semantic
   data and tier-aware merging, reconciles excluded or deleted sources and
   saves the manifest. It then regenerates project communities and reports with
   native `cluster-only --graph <project-graph> --no-label`.
5. Report which sources the run covered, how current the result is and what
   limits apply. If host token counts are unknown, report them as unavailable
   in the workflow result. The placeholder values in internal files provide no
   usage measurement. Preserve incomplete runs for diagnosis and report any
   failed run as failed even when it created output files.

The chunk JSON schema belongs to the internal extraction tool. The public skill
still returns the normal text/JSON invocation result. No extra model API, automatic
source edit, reference refresh or labeling service is introduced.

# Independent Graphify datasets

A single installation of Graphify 0.9.105 handles both independent datasets.

| Selection | Scan root | Output | Files scanned |
| --- | --- | --- | --- |
| `project` (default) | Checkout root | `graphify-out/` | Supported project code and package manifests such as `Cargo.toml` and `pyproject.toml`. Git exclusions apply. |
| `reference` | `ref_src/` | `ref_src/graphify-out/` | Supported code only; Git exclusions are disabled |

```powershell
python tools/graphify/refresh.py --graph project
python tools/graphify/refresh.py --graph reference
./tools/bootstrap/bootstrap.ps1 -Graphify
```

These commands create missing graphs and refresh existing ones for their
selections. Bootstrap runs both selections and fails if either fails. With
`-All`, it provisions the sources before refreshing the graphs.

When closing a task, the main session [refreshes the project graph](../../.agents/skills/TA-Graphify-refresh/SKILL.md)
once on the final local `master` in the primary checkout, after
[task cleanup](../../.agents/skills/TA-WF-Main-close-task/SKILL.md). It runs
`python tools/graphify/refresh.py --graph project` and records the checkout,
the commit SHA including any plan-removal commit, and the working files the
graph used. Those inputs can be newer than the verified commit selected for
closing or publishing the task.

Worktree creation copies both existing graph directories from the primary
checkout. If a copy is missing or stale, use `rg` and inspect the source
definitions. Refreshing the reference graph is a separate operation that requires
explicit selection. If reference sources are missing, provision them with
bootstrap `-Sources`. The reference graph excludes `vAmigaTS/` because its
assembly formats are unsupported. It also excludes JSON vectors, generated
directories and binary formats. The reference scan includes other supported
code in `ref_src/`, such as C/C++ and Verilog. A parser error can leave missing
symbols even in a file with a supported extension.

`--root <checkout>` selects the target checkout. Use it when targeting an older
checkout with the script from the invoking checkout. Without this option, the
script selects the checkout it belongs to, regardless of the current
directory. Project paths are relative to the checkout, and reference paths are
relative to `ref_src/`. Before importing Graphify, the command sets `GRAPHIFY_OUT` to `graphify-out`,
applies the saved Git-ignore settings explicitly and resolves copied root sidecars
in the selected checkout. Graphify keeps its cache, manifests, labels, reports,
HTML, locks and extraction state within that output directory.
Never share mutable graph state across worktrees. The nested reference output is
copied with `ref_src/`, without overwriting tracked `ref_src/.graphifyignore`.

The command uses Graphify's extraction, reconciliation, clustering and reports.
Graphify skips extraction when it can verify that the saved build matches the
current inputs. During a rebuild, the adapter caches resolved source paths.
It uses an existing Graphify interpreter or finds the uv tool environment.
It performs no installation or upgrade and leaves the installed package as is.
It reports an explicit failure on unsupported versions. When it relaunches,
it preserves the arguments and status, sets `PYTHONHASHSEED=0` only when absent,
and uses UTF-8 output. `GRAPHIFY_MAX_WORKERS` keeps its usual worker-limit behavior.

When you refresh the project graph, Graphify updates the symbols and relationships
it finds in the code and package manifests it scans.
It removes older records sourced from documents, media
and ordinary configuration, including links between code symbols that came from
those files. Use Obsidian or the [Amiga RAG](../../.agents/references/developer-setup.md#5-domain-hardware-knowledge-local-vector-rag-amiga-rag)
to search documentation.

For native traversal without query-stamp, query-log or bytecode writes, use
`python tools/graphify/read.py query "<question>" --graph graphify-out/graph.json`.
To inspect a node and its connections using its full ID, run
`python tools/graphify/read.py explain "<node ID>" --graph graphify-out/graph.json`.
The query operation uses the ID as search text and can start from other nodes.
The pinned raw CLI writes a query stamp. The adapter suppresses that write
only in its own process and leaves the installed package unchanged.
The query helper accepts an explicit `--graph` and an optional directory
`--scope`. For example, run `python tools/graphify/query.py "Paula" --graph reference --scope minimig`.
The helper filters nodes and edges before traversal using a disposable view under
`.agent/tmp/`. See the [query procedure](../../.agents/skills/TA-Graphify-query/references/query.md)
for provenance and write restrictions.
Keep the repository's graph skills when installing or updating Graphify.

Focused checks:

```powershell
python tools/verify/verify.py test python directory tools/graphify/tests
python tools/verify/verify.py test python
```

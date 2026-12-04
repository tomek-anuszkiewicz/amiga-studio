# Refresh the selected code graph

The project and reference datasets have separate source roots and outputs.
The [Graphify tool README](../../../../tools/graphify/README.md) explains how
the tool chooses those roots and its interpreter, which tool owns the outputs
and caches, how copying works and how failures are handled.

Use the existing refresh command with the graph and source root the user
selected. For a project refresh, run it in the primary checkout or
the selected task checkout and report which sources it covered. The refresh
requires neither publication nor a record of the language check. When closing a task,
refresh only the project graph in the primary checkout on final local master.
The [procedure for closing a task](../../TA-WF-Main-close-task/SKILL.md#keep-the-final-plan-and-clean-up-selected-resources)
defines when to refresh the graph after checking and removing selected task
resources, and which source to record.
Task worktrees use copied graphs and direct source inspection if needed.
Refresh the reference graph manually when the user requests it. Bootstrap
`-Graphify` and the Graphify stage of `-All` produce both datasets. A query
or ordinary preparation does not authorize creating reference data.

A project refresh updates the graph from supported code and package manifests
and removes older graph records from excluded inputs. Search documentation in
Obsidian or the Amiga RAG.
Do not add a merged graph, watch service, labeling backend or optional upstream
pipeline. Preserve tracked `ref_src/.graphifyignore` during worktree provisioning
and the repository-owned skill when the installed package changes.

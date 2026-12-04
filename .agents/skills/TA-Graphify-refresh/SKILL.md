---
name: TA-Graphify-refresh
description: Refresh the explicitly selected project or reference code graph.
---

# Refresh the selected code graph

Apply the [result contract](../../references/workflow-contract.md).
Use the explicitly selected project or reference graph, source root and output
scope. When you [close a task](../TA-WF-Main-close-task/SKILL.md), refresh the
project graph on final local master after the selected branch, worktree and
plan removal steps. Record the checkout, actual SHA and working files the
refresh used, including any newer than the published commit. The reference
graph requires a separate explicit selection.
Follow the [refresh procedure](references/update.md).

Confirm the selected source root, ignore configuration and output directory.
Run `python tools/graphify/refresh.py --graph <selected-graph>`. The command
creates a missing graph when its sources are available. Wait for it to
finish, then compare the [saved graph records](../../../tools/graphify/README.md#check-which-sources-the-saved-graph-represents)
with the selected checkout and working files. Report the command, changed graph
files, input differences and any source inputs the saved records cannot confirm.
The worktree provisioning script copies existing graphs when it prepares a worktree.

Stop after refreshing the selected graph. Refreshing another graph, installing
packages or updating the Amiga RAG requires its own selection.

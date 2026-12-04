---
name: TA-Graphify-refresh
description: Refresh the explicitly selected project or reference code graph.
---

# Refresh the selected graph structure

Apply the [result contract](../../references/workflow-contract.md).
Use the explicitly selected project or reference graph, source root and output
scope. When you [close a task](../TA-WF-Main-close-task/SKILL.md), refresh the
project graph on final local master after cleanup. Record the checkout, actual
SHA and applicable working inputs, including any newer than the published
commit. The reference graph requires a separate explicit selection.
Follow the [structural refresh procedure](references/update.md).

Confirm the selected existing graph/configuration and source scope. Run
`python tools/graphify/refresh.py --graph <selected-graph>`. Wait for it to
finish, then inspect the resulting files and identify the inputs they describe.
Report the command, the changed graph files and any limits on their freshness.
The worktree provisioning script copies existing graphs when it prepares a worktree.

Stop after refreshing the selected graph. Refreshing another graph, installing
packages or updating the Amiga RAG requires its own selection.

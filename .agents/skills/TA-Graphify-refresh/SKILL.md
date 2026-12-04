---
name: TA-Graphify-refresh
description: Structurally refresh one explicitly selected graph using the existing producer without semantic extraction.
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
If the refresh carries forward semantic data, report whether you have separate
evidence that it reflects changes in meaning. The worktree provisioning script copies
existing graphs when it prepares a worktree.

Stop after structural refresh. Do not extract semantics, refresh another graph,
install packages or start an indexing campaign without that scope.

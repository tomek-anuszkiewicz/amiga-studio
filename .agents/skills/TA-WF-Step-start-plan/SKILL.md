---
name: TA-WF-Step-start-plan
description: Start a selected plan in its authorized task worktree using the existing provisioning script.
---

# Start the selected plan

Apply the [result contract](../../references/workflow-contract.md).
Use the selected plan, source checkout, target branch and base, and provisioning
scope.

Check existing branches, worktrees and work already in progress. Resume an existing plan in
its recorded checkout. For a new selected task worktree use the
[provisioning command](references/provisioning.md#create-a-task-worktree) directly.
The script copies local assets. If an input is missing or the branch or path
already exists, report the obstacle. Do not silently switch destinations.
On Windows, run the
[compiler cache step](references/provisioning.md#prepare-the-windows-compiler-cache)
after successful provisioning or when entering an existing checkout. Run it
from the selected checkout before its first build.

If the request includes a plan copy, copy the selected plan and required
linked inputs to the same relative locations. Keep the task ID and tell the
user which plan governs the work. Report the checkout, branch, plan path,
commands you ran and any partial failures. This step requires no source hashes,
additional receipts or declaration of delivery.

A standalone provisioning request ends with the checkout, branch and plan
result. When Implement Task calls this skill, the main session supplies the
verified archive registration path and uses the prepared checkout for implementation.

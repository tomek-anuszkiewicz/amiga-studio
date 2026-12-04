---
name: TA-WF-Step-collect-task-records
description: Copy finished task outputs and logs to the selected task archive.
---

# Copy task outputs and logs

Apply the [result contract](../../references/workflow-contract.md). After the
tests and other processes that write task outputs finish, use the
[artifact tool](../../../tools/artifacts/README.md#preserve-task-outputs) to
copy their results and logs. For a dedicated checkout, use the tool's default
output directories and pass any custom locations with `--include`. For the
shared primary checkout, take the exact report files or run directories from
the task's command output and pass each with `--include`. Use the same option
with the plan's path relative to the checkout when asked to retain that plan.
Use the task and execution IDs to locate the selected archive in the primary
checkout. Copying can proceed without a telemetry registration or time window.

For selected whole files outside the checkout, such as completed session logs,
use the [capture guide](../../../tools/telemetry/README.md#copy-selected-files-to-the-task-archive).
If a copy fails, keep its source and all earlier copies. When retrying, use the
archive paths already reported. Report the destinations and any paths you could
not copy.
Stop after copying.

---
name: TA-WF-Step-collect-task-records
description: Copy finished task outputs and logs to the selected task archive.
---

# Copy task outputs and logs

Apply the [result contract](../../references/workflow-contract.md). After the
tests and other processes that write task outputs finish, use the
[artifact tool](../../../tools/artifacts/README.md#preserve-task-outputs) to
copy their results and logs. For a dedicated checkout, use the known output
locations and include any custom paths. For the shared primary checkout, supply
the paths produced by the task. When asked to retain a plan while closing a
task, pass its exact path relative to the checkout with `--include`.
Use the task and execution names to locate the archive. You can copy files
without a telemetry registration or time window.

For selected whole files outside the checkout, such as completed session logs,
use the [capture guide](../../../tools/telemetry/README.md#copy-selected-files-to-the-task-archive).
If a copy fails, keep its source and all earlier copies. When retrying, use the
archive paths already reported. Report the destinations and any paths you could
not copy.
Stop after copying.

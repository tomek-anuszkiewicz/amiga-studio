---
name: TA-WF-Step-register-execution
description: Register the selected thread and verify its saved registration in the primary checkout.
---

# Register the selected thread

Apply the [result contract](../../references/workflow-contract.md).
The main session performs registration. Use the
[capture guide](../../../tools/telemetry/README.md) for commands and formats.

For implementation startup, resume or standalone registration, use the selected
task and execution IDs and observe the actual initiating thread ID. Follow
[Register or resume an execution](../../../tools/telemetry/README.md#register-or-resume-an-execution)
against the primary checkout. Return the receipt, verified `registration.json`
path and any service state observed by the registration command. Implement Task
continues to checkout preparation or implementation as soon as the archive
registration is verified. A standalone request ends at the registration result.

When the caller separately selects collection of historical or native-only
records, pass the observed start time to `start` for a historical interval.
Supply the turn ID if a session log or another record identifies the first
turn in the interval.
Record each continuation. When stopping, record the last included boundary and allow records
that belong to the execution to arrive late. Leave both shared Compose services
running and stop before collection.

Include the actual output location and observations in the common result.
Use existing archive files directly for the handoff.

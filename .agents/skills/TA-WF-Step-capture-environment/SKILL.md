---
name: TA-WF-Step-capture-environment
description: Capture a portable environment inventory and save it with the task's archived logs.
---

# Capture a portable inventory of the selected tools, dependencies and governing workflow

Apply the [result contract](../../references/workflow-contract.md).
Capture the selected software tools, dependencies, checkout and governing
workflow.
The main session uses the commands and formats in the
[capture guide](../../../tools/telemetry/README.md).

Run the capture command from the selected task checkout. Save its JSON inventory
in the primary checkout under
`.agent/task-archives/<task>/<execution>/logs/environment.json`, using the existing
task and execution IDs. If that name already exists, choose a fresh name in the
same directory and preserve the earlier inventory. Create the parent directory
before capture. Without task context, use an explicitly selected archive location.

Pass the revision that governed the execution as `--governing-commit`. If
that revision is unknown or unavailable, report the missing input. The saved
`governing_commit` lets readers look up the configured role defaults in Git.
To report the model and reasoning effort a session used at a particular turn,
pass its selected session log and turn with `--rollout` and `--turn-id`. With
just the log, the inventory reports the latest recorded context. Report any
settings the selected records could not verify. Keep the tool probe results,
installed and declared dependencies, checkout and Git object identities, and
the limits of those observations. Keep the inventory beside the
task's session logs, telemetry and test reports. The capture command can run
without the Receiver or Collector. Return the inventory location and digest.
Stop after capture.

Include the actual output location and observations in the common result.
Refer to existing archive files directly without making a duplicate handoff
copy.

# Capture a selected task execution

The primary checkout stores private session logs, telemetry and task reports in
`.agent/task-archives/<task>/<execution>/`.
Each execution records selected conversation turns and the threads the tools
trace back to them. The task ID names the work, and the execution ID selects
the capture directory. Work item, run and round IDs identify work within that
execution. Use the thread ID and the OTLP field `conversation.id` to match
events to the Codex conversation log. A `turn.id`, when present, identifies
the turn within that conversation. The CLI pilot observed it on selected spans.

## Case reports

Pass `AMIGA_TEST_TASK_ID` and `AMIGA_TEST_EXECUTION_ID` when running a test or
benchmark for an assigned task. The launcher reserves
`test-runs/<UTC-milliseconds>_<invocation-id>.md` in that execution's archive
in the primary checkout. The host launcher writes these reports directly and
works without a Receiver. Child reports record their parent invocation ID.
Launchers also accept `AMIGA_TEST_WORK_ITEM_ID` and `AMIGA_TEST_ROUND`.

With either ID missing or with the legacy `standalone` task ID, the launcher
discards case reporting and runs the command as usual. Task context comes
solely from the supplied IDs.

Open the Markdown report at the printed path for links to the native journal,
logs and child reports. The journal records case events as they happen. If the
journal has no finish event, the invocation's outcome is unavailable. If a
case start has no result, the case's duration and outcome are unavailable.
Each verification invocation reruns its selected groups and collects the child
reports from that run.

## Starting inputs

Before implementation, use `TA-WF-Step-capture-environment` to record the
software environment where the work will run. The inventory records selected
tools, dependencies, checkout inputs and the governing workflow revision.
From the task checkout, save the JSON inventory in the primary checkout at
`.agent/task-archives/<task>/<execution>/logs/environment.json`, using the task's
existing IDs. Create the parent directory first. If that filename exists, use a
fresh name in the same directory and preserve the earlier inventory. Without
task context, use an explicitly selected archive location. This file stays with
the task's session logs, telemetry and test reports without requiring a running
Receiver or Collector.
Select the known revision that governs the execution, following the
[capture skill's governing revision rule](../../.agents/skills/TA-WF-Step-capture-environment/SKILL.md).
Select the relevant local tools. Identify the actual shell with `--shell <name>`
and inspect a locally available Collector image with `--docker-image <reference>`.
To record observed client settings, supply
`--rollout <selected-session.jsonl> --turn-id <observed-turn-id>` to the capture
command. The inventory reports the client observation as unavailable when that
source is missing. The executable probe records the version of Codex it finds
on `PATH`. Use `--node-project <repository-relative-directory>` for each selected
local Node project. To compare inventories, supply two saved in the current
format (version 3). Capture a new inventory for the current execution if you
need a format 3 record. The inventory keeps portable Rust compiler and
toolchain versions and installed cross-compilation targets. It omits the
compiler's host target and the active toolchain's host-specific suffix.
Comparisons apply the same filtering to earlier format 3 records when
reading them.

```text
python tools/telemetry/environment.py capture --output <primary>/.agent/task-archives/<task>/<execution>/logs/environment.json --governing-commit <revision>
python tools/telemetry/environment.py compare <saved-inventory.json> <fresh-inventory.json> --output <differences.json>
```

Keep approved task-specific plans, test designs, acceptance criteria, decisions
and attachments under `.agent/tasks/` or another selected ignored location.
Keep a version map under `.agent/tmp/task-inputs/<task>/` for approved inputs,
files selected for handoff to another agent, and versions explicitly retained
for history. Include each attachment the decision or recipient depends on.
Draft edits need no intermediate copies.

At approval, record how to recover the exact bytes of each selected input. Use
the path at an immutable Git commit if it contains those bytes. For ignored or
dirty inputs, keep one verified copy before changing the selected bytes. Use
ordinary file copy and SHA-256 commands to verify the destination against the
source. Reuse an existing verified copy with identical content. Preserve earlier
accepted versions and existing archive records. If the recipient needs a worktree
copy, reference the existing provisioning copy when it contains the selected bytes.

For each selected version, record the task, original relative path, version,
which approval or transfer it belongs to, SHA-256 and where to find the copy
or Git object.
When a decision depends on an earlier version, compare the selected inputs
once when making that decision. Report any required version you cannot recover
as a gap. A recorded hash alone cannot replace the saved bytes.
To answer what changed since approval, compare the approved input with the
current working file.

### Explicit starting input commits

An explicitly selected starting input commit may retain named ignored paths
in Git. Apply [ordinary commit preparation](../../.agents/skills/TA-WF-Main-commit-changes/references/commit-preparation.md)
and verify recovery from that commit. Preserve its reachability from delivered
history and a surviving authorized branch. For either retention route, record
governing workflow, starting code, final code and reviewed candidate identities
separately. For Git retention also record the original blob locators.

## Register an execution for implementation

Use the primary checkout for storage even when invoking the procedure from a
linked worktree. Run the commands under the host account that can access the
selected Git checkout and the Codex sessions. Provisioning and service upgrades
also require Docker access. The primary checkout must
ignore the entire archive and contain no tracked files there. Use the plan's
task ID and a unique execution ID for each recording attempt. Retain the IDs
with the execution context for the plan.

### Provision the shared services and configure Codex

In Docker Desktop on Windows, enable startup at sign-in and use the Linux
container engine. Provision once with Docker running. The Codex user
directory needs both `sessions` and `archived_sessions`, even if the archive
is empty.

```text
python tools/telemetry/register.py provision --project <primary>
```

If the Codex client uses a directory other than the tool's default, add
`--codex-home <directory>` with the actual directory.

```text
python tools/telemetry/register.py provision --project <primary> --codex-home <directory>
```

Compose publishes the receiver on `127.0.0.1:4318` and keeps the Collector on the
private project network at `http://collector:4318`. Both use `unless-stopped`.
The primary archive stores task registrations and each execution's Collector
output. At startup, the receiver reads the registration files to build an
in-memory thread index. After it successfully saves a registration change or
an admission timestamp, it updates the index. Incoming log and trace requests
use that index, including requests for closed intervals and delayed events,
so the receiver can handle them without scanning the files again. Registration
commands still validate the selected files on disk. After a direct archive edit,
restart the receiver to rebuild the index.
The primary checkout's ignored, untracked `.agent/tools/workflow-capture/`
stores private Compose settings, deployed service files, the host's Git
validation, Receiver state in `receiver/` and Collector writes in `collector/spool/`.

The command scripts `register.py`, `upgrade.py`, `records.py` and
`environment.py` run on the host. The saved service revision keeps the source
tree's relative paths for the Compose manifest, the
[Collector configuration](collector/collector.yaml), the [Receiver package](receiver/)
and the [shared modules](common/) used by the host and Receiver. Compose starts
the Receiver as a Python module from the saved directory. Host command code
stays in the checkout, so edits limited to that code leave the published
revision ID intact.

The host reads the deployed directory selected by
`.agent/tools/workflow-capture/compose-settings.json` in the primary checkout
and checks its file list and revision ID before using it. These installation
settings select the service revision and configuration. The task and execution
IDs still select the capture files. The host also recognizes the two
historical flat layouts. The eleven-file layout and new revisions use HTTP
control. The ten-file layout requires the legacy flag when closing a
registration. The installed services continue using their saved revision
until an explicit upgrade.

The Receiver mounts its code, the Git validation directory and the two
required Codex session directories read-only, alongside the writable archive,
Receiver state and Collector spool. Mounting the Git validation directory lets
a running Receiver pick up the host's atomic updates when it discovers a linked
worktree. The Collector mounts its configuration
read-only and writes only to the dedicated `collector/spool/` directory.
The receiver publishes complete Collector writes as individual JSONL files
under the matching execution's `otel/` directory. It checks the output route,
keeps the original bytes, and retries complete spool files after a service restart.
Existing `logs.jsonl` and `traces.jsonl` files remain readable.

#### Update a host-side capture installation

Inspect the installation from the published primary checkout before choosing a
maintenance window. The report identifies the installation and port, the saved
and published revisions, and the open task and execution IDs with their root
threads. It obtains readiness from the installed Receiver's `/status`
endpoint, which checks access to the Collector and archive. If the endpoint
cannot be reached or returns an HTTP error, the report includes `ready: false`
and the command exits with status 1. Publication alone triggers no service action.

```powershell
python tools/telemetry/register.py status --project .
```

Use the private host account that provisioned capture. In the agreed window,
start any stopped installed Receiver or Collector container through Docker
Desktop. Run status to confirm both services are ready. Maintenance requires
both services to be ready before closing existing registrations or upgrading.

```powershell
python tools/telemetry/register.py status --project .
```

Open registrations can continue across an upgrade that reuses the same archive,
Receiver state directory and Collector spool. The Receiver loads the saved
intervals when it starts. If the upgrade moves any of these directories, plan
time for every open interval to finish before service replacement.

Whenever you close an interval, have its registered owner stop it at its actual
last included time from the selected root or continuation thread. Supply the
observed turn ID when available. A task in one session needs one bounded interval.
Include a continuation only when explicitly selected. Choose the stop command
from the `control` field in the status report.

If `control` is `http`, use the [normal stop command](#continue-and-close-an-interval).
Registration uses authenticated loopback HTTP at the installed revision even
when the checkout has changed. The exporter credential alone grants no
registration authority.

If `control` is `legacy`, use the following command after both old services are
ready. It validates the private saved code and installed container ownership
before running that saved controller in the exact Receiver container.

```powershell
python tools/telemetry/register.py stop --legacy-installed --project . --task <task> --execution <execution> --at <covered-utc> --turn-id <covered-turn-id>
```

Stop on authentication or ownership errors. After an uncertain HTTP reply,
inspect the selected registration before retrying. Use the legacy flag only
for a verified snapshot that predates the HTTP API.

For a move, rerun status to confirm every interval has an end time. Before
applying the published revision, keep both old services available while the
exporters flush and the services process delayed writes. Verify both old
services are ready for the upgrade.

```powershell
python tools/telemetry/register.py status --project .
python tools/telemetry/upgrade.py --project .
python tools/telemetry/register.py status --project .
```

The upgrade verifies the installed revision and recreates only `receiver` and
`collector`. It retains their Compose project name, port, credentials, spool,
registry and archives. Other services in the Compose project keep running.
By default the upgrade reuses the saved Collector image. To use the Collector
image pinned in the checkout for new installations, run the upgrade with
`--update-collector`. The command saves the new image pin after both services
are ready.

```powershell
python tools/telemetry/upgrade.py --project . --update-collector
```

Before accepting the new revision, the command checks readiness. If the switch
fails, it attempts to restore the previous capture revision and checks that
it is ready. Docker commands and readiness checks in recovery share a new
180-second deadline that excludes time spent on the failed upgrade. If recovery
copies Collector files back to the old spool, the command waits for the copy to
finish even if the deadline passes. Time spent copying leaves less time to
restart the previous services. When the selected revision is already installed,
the command returns `already_current` after it confirms readiness and, if
needed, moves the old Receiver directory to its backup location.

After a successful upgrade, [confirm a fresh event](#confirm-telemetry-for-maintenance-or-diagnostics)
from the actual Codex client using a new proof execution. Close its registration
after confirmation. Retain the upgrade, status and proof results with the maintenance record.

If an interruption leaves the previous revision in the saved settings and the
services unavailable, keep the private service directory. From the same source
checkout and maintenance window, restore the revision recorded in the settings.
The command checks the old snapshot and accepts only containers belonging to
the two known revisions of this deployment.

```powershell
python tools/telemetry/upgrade.py --project . --rollback
```

Include `--update-collector` alongside `--rollback` if the interrupted upgrade
used that option. It identifies the revision being replaced so the command can
verify that any partially replaced containers belong to this cutover.

Record the rollback outcome, then [confirm a fresh event](#confirm-telemetry-for-maintenance-or-diagnostics)
from the restored revision and close the proof interval. If you restored a
revision that predates the REST API, use its matching saved controller during
the agreed window.

A terminated controller can leave an empty `receiver/control-mutation`
directory in the private service root. Capture control and upgrades report
busy while it exists. Verify the previous operation has ended and no other
host controller or receiver request is in flight. With the operator's
approval, remove only that empty directory before retrying the selected
operation. For an installed archive layout, the marker remains at
`.agent/task-archives/_receiver/control-mutation` until migration.

#### Move service state out of task archives

The installed Compose manifest determines the active runtime paths. A saved
flat code directory may already use the service directories below. When the
manifest uses the previous `_receiver/` paths, host commands keep using them
while that revision is installed. A new installation uses the service
directories below immediately.

```text
.agent/tools/workflow-capture/
  compose-settings.json
  compose/<revision>/
  authority/
  receiver/                 # lineage cache, locks and control state
  collector/spool/          # Collector files waiting for the Receiver
```

Use the normal upgrade command in the agreed maintenance window after all task
registrations are closed. Pause other capture controllers until it finishes.
The upgrade claims both old and new control directories, stops only the two
capture services, copies the lineage cache and the files in the Collector spool,
and recreates the services with their new mounts. It retains the Compose
project, port, credentials and existing task archives. The archive directories
for individual tasks and executions keep their existing paths.

For each runtime copy, the upgrade writes an ignored temporary file on the
same filesystem outside the destination runtime directory. After closing the
file, it uses an atomic rename to give it its final name and refuses to replace
an existing entry. If a write is interrupted, the original stays intact and
any incomplete copy stays outside the queue. If the platform or filesystem
cannot perform the atomic rename, the upgrade fails and leaves existing
entries intact.

After the new services are ready, the old `_receiver/` directory moves to
`previous-layout/<old-config-id>/receiver/` under the private service root.
This host-only copy retains historical files and credentials without mounting
them into either container. Keep it for recovery. A conflicting destination stops
the operation and preserves both copies. After a handled failure, the command
tries to restart the old services. If it attempted to start the new services, it
first copies their Collector spool files back to the old spool.
For an interrupted switch, use the documented `upgrade.py --rollback` operation
from the same checkout; preserve both runtime directories until it succeeds.

The settings save records `previous_layout_config_id` with the newly installed
revision until the old directory is retained. If the switch succeeds but the move
fails, retry the normal upgrade or `--rollback` from the same installed revision's
checkout. Both routes check readiness and finish the move before reporting
`already_current`. If the move finished before the interruption, the retry finds
the backup at its expected destination and removes `previous_layout_config_id`
from the saved settings. A collision, a missing source and backup, or a
different selected revision leaves the operation incomplete and preserves the
files. An older failed attempt without previous-revision attribution
also reports incomplete retention rather than guessing which backup to use.

An older installation that still stores Compose settings or deployed code under
`_receiver/` needs its matching earlier migration procedure first. The current
commands reject those legacy aliases rather than mounting them into a service.

#### Configure Codex exporters

After initial provisioning, the operator who ran `provision` backs up the
selected Codex client's global user `config.toml` and edits it to enable
permanent log and trace exporters. Copy the `client_token` value from
`<primary>/.agent/tools/workflow-capture/compose-settings.json` into both
headers in place of `<private-client-token>`. Keep the value out of output,
logs and archived files. If you selected a different Receiver port, use it in
both endpoints.

```toml
[otel]
exporter = { otlp-http = { endpoint = "http://127.0.0.1:4318/v1/logs", protocol = "json", headers = { x-amiga-codex-capture = "<private-client-token>" } } }
trace_exporter = { otlp-http = { endpoint = "http://127.0.0.1:4318/v1/traces", protocol = "json", headers = { x-amiga-codex-capture = "<private-client-token>" } } }
metrics_exporter = "none"
log_user_prompt = false
```

Reload the client if needed. For client setup and diagnostics, use the
[telemetry check](#confirm-telemetry-for-maintenance-or-diagnostics) in the
desktop or IDE client that will do the work. A process-local CLI override
produces telemetry only for that CLI process. Logs can include private tool
arguments and outputs even when prompt logging is disabled.

### Register or resume an execution

Run the start command from the actual initiating thread. Establish its
`CODEX_THREAD_ID` independently of the archive and provide the stable task and
execution IDs. The command reads the saved installation and asks its Receiver
for status before sending an authenticated registration request. An unavailable
Receiver or a failed readiness check stops the command. The Receiver validates
the actual thread's rollout before registering it. Registration retains the
180-second deadline used for confirming fresh telemetry.

```text
python tools/telemetry/register.py start --otel --project <primary> --task <task> --execution <execution>
```

If the readiness check stops `start`, use the host account that provisioned
capture and start any stopped Receiver or Collector container for this
installation in Docker Desktop. Follow the [installed-service maintenance steps](#update-a-host-side-capture-installation)
to check the saved installation. Run `python tools/telemetry/register.py status --project <primary>`
and retry `start` only after status reports `ready: true`.

Before reporting success, the host opens `.agent/task-archives/<task>/<execution>/registration.json`
in the primary checkout. It verifies an open OTLP registration for the selected
repository, task, execution and initiating thread. It also checks that the
Receiver receipt describes that registration. Exit 0 with `status = registered`
and the absolute `registration_path` is the result required for Implement Task.
Keep the receipt and proceed to checkout preparation or implementation immediately.

To resume in the same initiating thread and open execution, run `verify` with
the recorded IDs. It reads the same archive file and returns `status = registered`
with its path. Its result depends on the saved registration and the current
thread. Collector delivery and the time since registration have no effect.

```text
python tools/telemetry/register.py verify --project <primary> --task <task> --execution <execution>
```

If the file is missing, invalid, closed or belongs to another task, execution,
repository or initiating thread, report the problem before proceeding. If a new
execution is needed, retain the task ID and choose a new execution ID. For an
interrupted start, inspect the saved registration with `verify` before retrying.

### Confirm telemetry for maintenance or diagnostics

After an upgrade or rollback, or when diagnosing Collector delivery, register
a dedicated execution in the actual client with `start --otel` and let the
client produce ordinary activity. Run `confirm` from the same thread to check
for a complete archived Collector record with an event time after registration.

```text
python tools/telemetry/register.py confirm --project <primary> --task <task> --execution <execution>
```

`confirm` polls every 250 ms and normally waits up to five seconds per call.
Exit 3 with `status = pending` allows another call before the original
180-second deadline. When the client flushes telemetry at turn end, finish
the activity and run `confirm` again. Exit 1 reports a failed prerequisite,
archive error or expired deadline. For an expired diagnostic attempt, close
the open registration and use a fresh execution ID if another attempt is needed.
Exit 0 with `status = confirmed` reports the archive path, byte range, record
indexes, digest, event time and observation time. Retain that proof with the
receipt and close the diagnostic registration.

An earlier file, native rollout, HTTP success or manually submitted sample
provides diagnostic information. Mark manual OTLP requests with
`X-Capture-Diagnostic: 1` and omit the private application header. The receiver
also marks uncredentialed requests as diagnostics. Diagnostic events are
available for testing admission and archive delivery. `confirm` requires an
active-client record.

### Continue and close an interval

From the explicitly selected continuation thread, use `include` to add it
to the existing open registration for the same task and execution. From the
root thread or a registered continuation, use `stop` to end that execution.
Both commands take the current thread ID from `CODEX_THREAD_ID`.
Pass an observed time with `--at` in ISO 8601 with a time zone offset and
add `--turn-id` when you have the turn ID at that boundary. Without `--at`,
the tool uses the current UTC time when it processes the command.

For a stopped or failed task, preserve the last included event and its turn ID
when available. If the receiver already admitted telemetry after a requested
historical stop, the command refuses that boundary and leaves the registration
open. Record the discrepancy and use the actual last included boundary before
retrying.

```text
python tools/telemetry/register.py include --project <primary> --task <task> --execution <execution> --at <first-covered-utc> --turn-id <first-covered-turn-id>
python tools/telemetry/register.py stop --project <primary> --task <task> --execution <execution> --at <covered-utc> --turn-id <covered-turn-id>
python tools/telemetry/register.py status --project <primary>
```

On success, `include` and `stop` print the action, the registration path,
task and execution IDs, thread ID, UTC boundary and supplied turn ID.
Use `status` and its `open_registrations` list to check whether the
registration is still open. A stop closes only the selected registration.
Both services continue to handle other open registrations and late events
that meet the registered time and turn bounds and match a covered thread.
The [procedure for closing
a task](../../.agents/skills/TA-WF-Main-close-task/SKILL.md#end-capture-for-the-selected-tasks)
uses this operation for each selected execution that still has an open interval.
For maintenance, follow the [upgrade procedure](#update-a-host-side-capture-installation)
for the installed runtime paths.

### Historical and dedicated CLI capture

Use `start` without `--otel` to capture a dedicated native session log. For a
dedicated CLI probe with OTLP, select `--otel` and use a unique execution ID
in the project.
Use `--at` with an observed UTC time to start a historical interval. Add
`--turn-id` when the session log or another record identifies the first turn
in that interval.

```text
python tools/telemetry/register.py start --project <primary> --task <task> --execution <execution> --at <observed-utc> --turn-id <first-turn-id>
```

You can still use these selections to capture historical intervals or native
session logs alone. Use the same OTLP/HTTP JSON endpoint in any dedicated CLI
probe and preserve its `--json` output as bytes. The earlier dedicated pilot found
identifiable spans and no identifiable metric points. Preserve the chosen
Collector image identity, configuration, source IDs and any transformation
when interpreting a dedicated probe.

The registration CLI has retired delayed activation, and the updated Receiver
rejects those requests. The host sends `after_turn` as `null` because installed
v1 Receivers require the field. A previously saved `after_turn_id` still bounds
archive inspection and telemetry admission. A registration saved with
`pending_after_turn_id` cannot admit telemetry. Close it with `stop` if it is
still open.

## Capture a stage

Keep the task and execution association in the existing registration and the
archived session or command records. Return selected archive paths in the
common result's existing `summary` or relevant check summaries. Use the fields
permitted by the [skill result schema](../../.agents/references/result.schema.json). Do not add an
`observations.capture` object. Save the actual paired results and any separately
produced verification reports as selected artifacts. For a failed attempt,
include its status and complete output.

If native patch events omit required content, use a scoped Git diff at the
stage boundary. Include newly created files and binary inputs separately when
the diff does not preserve their bytes. The accepted history records tool
events and observable changes at command and stage boundaries. A script can
write and restore a file within one command, leaving an empty stage diff.
If the script never emits those contents, the history cannot show the internal
writes.

## Copy selected files to the task archive

Use the [artifact tool](../artifacts/README.md#preserve-task-outputs) to gather
the task's usual test results and logs. Use `records.py preserve` for selected
whole files such as completed session logs outside the checkout. The task and
execution IDs select the destination directory. The command can create the
directory and does not read a registration or contact the capture services.

```text
python tools/telemetry/records.py preserve --primary <primary> --task-id <task> --execution-id <execution> --input <selected-files.json>
```

Use stable IDs for the selected files. A path into the execution directory names
an already preserved file; otherwise use the known absolute source path and the
desired path relative to the execution directory. Set `complete` after observing
the producer finish writing, such as after it exits. A producer already writing
to the execution directory can continue at the same path.

```json
{
  "files": [
    {"id": "main-session", "source": "<absolute source path>", "path": "sessions/main.jsonl", "complete": true},
    {"id": "verification-log", "source": "<absolute source path>", "path": "logs/verification.log", "complete": true}
  ]
}
```

The command prints the archive path for each copied or retained file. If the
requested name is occupied, use the alternate path it prints. The command
copies files without comparing their contents. If a write fails or the
producer is still writing, keep the source. Fix the problem or wait for the
producer to finish, then retry with the same IDs and reuse the reported paths
for completed copies. The command creates no archive revision, manifest or
report when closing the task. Select archive analysis and assessment separately.

## Inspect an existing archive revision

`records.py check` remains available for historical revisions that already have
manifests. New tasks preserve whole session files through `records.py preserve`;
this copying does not create revisions or manifests. Keep the observer input
outside the archive files it checks.

```text
python tools/telemetry/records.py check --primary <primary> --task-id <task> --execution-id <execution> --revision <revision> --expect <observer.json>
```

Pass an observer JSON object with `identity`, the expected `threads` list, and
`rows` keyed by `starting_inputs`, `registration_lineage`, `communication`,
`tools_skills`, `timing_progress`, `usage_verification`, `change_history`, and
`integrity_survival`. A row can carry independent `checks` and known `gaps`, or
an explicit reason under `not_exercised` or `unavailable`. An exact file check
uses the expected archive-relative path and the digest of its independently held
source, for example `{"kind":"archive","path":"cli/covered.jsonl","sha256":"<digest>"}`.
In the starting-input row, check only the required approved, handed-off or
explicitly retained versions. Use `git_blob` for approved input bytes retained
in Git and `archive` for selected copies. A missing expected approved version
remains a gap. Use `commit_ref` for required ancestry and `source_range`
for selected original JSONL byte ranges. Check exits with status 1 when the
report contains gaps.

## Selected timing reports

To preserve a verification timing report, save a task-local selection record
from the actual invocation's output. The verifier creates the original report
and prints its path and SHA-256 digest. The preservation operation copies that
report to the archive and writes a receipt. Select both final profiles if both
were required. Select a failed attempt or diagnostic only when requested, and
use its actual outcome. For a diagnostic, also supply the exact invocation.

The selection identifies the task, profile, attempt, reviewed candidate, actual
outcome and report path relative to the source checkout. Use the path printed on
the verifier's `[TIMING] Report generation` line and the digest printed on its
`[TIMING] Report SHA-256` line. The report's immediate parent directory supplies
the attempt ID. Current commit and milestone reports use the diagnostics directory
too. Keep their actual profile names. Use the invocation's exit status and
report to establish the outcome. Keep the selection with the archived report
and receipt. When comparing durations, match the selected
commands, build or coverage settings, host and input conditions. A duration
applies to the command as timed in that invocation.

Copy the named report and receipt using the explicit surviving primary and
source checkouts. This command works with or without a telemetry registration:

```text
python tools/telemetry/records.py preserve-timing --primary <primary> --source-checkout <task-checkout> --task-id <task> --input <selection.json>
```

```json
{
  "task_id": "<task>",
  "profile": "commit",
  "attempt": "<attempt>",
  "candidate": "<reviewed-candidate>",
  "outcome": "passed",
  "path": ".agent/tmp/verification/diagnostics/<attempt>/test-runtime-report.md",
  "sha256": "<producer-digest>"
}
```

Use profile `milestone` for that profile's report. A selected diagnostic uses
profile `diagnostic` and additionally supplies its exact `invocation`. Its directory
name is also the attempt ID, which is 32 lower-case hexadecimal characters. Supply
the actual reviewed candidate and outcome for either route. The source checkout
may also be the primary.

The copy procedure checks Git identity and the ignored source and destination
paths. It hashes the selected bytes and publishes `test-runtime-report.md`
and `receipt.json` together in
`.agent/task-archives/<task>/.timing-reports/<attempt>/`.
The command prints `preserved` or `reused`, the receipt path and the SHA-256
digest. It reuses only an identical complete entry. Before removing the original
report, inspect the receipt and confirm the report beside it matches that
digest. On collision, unreadable source or hash mismatch, keep the originals
while resolving the failure. The receipt confirms
the copy of one timing report. If an approved input still needs preservation,
keep its source checkout and snapshot until the user selects its archive or
Git location.

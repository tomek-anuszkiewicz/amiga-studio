# Local task artifacts

These tools report local storage usage, and preserve task outputs.

## Record engineering decisions

When the user requests a diary entry, add it to the Rolling Changelog in
`DIARY.md`. Follow the [history criteria](../../.agents/skills/TA-WF-Step-compact-diary/SKILL.md#history-criteria).
At milestone closure, use the [diary compaction procedure](../../.agents/skills/TA-WF-Step-compact-diary/SKILL.md)
to move lasting decisions and their supporting results into the relevant chapters.

## Assess local storage

When the user requests a storage assessment, run this command from the
repository root.

```text
python tools/artifacts/report_artifact_disk_usage.py
```

The report measures `target` and `.agent/tmp` and lists their largest directories.
For the files still present, it groups logical file sizes by creation date,
modification date and the later of those two dates. Report when you made the
observation and list any missing timestamps, scan errors or excluded links.
Exact disk allocation, historical growth, work sessions and last access are
outside the report's scope. Copies and extracted files may retain old timestamps.

Compare the older date groups against recent activity, the purpose of each
directory and the status of the task. Old build dependencies may still be needed,
and a recent build can be large during normal use. Check the context before
treating data as unused. If you recommend removing files, cite their observed
sizes and explain why they can be removed. When ownership or task status is
uncertain, say which files or tasks you could not identify and keep those files
out of the recommendation. Report current disk usage without estimating lasting
savings.

Remove files only after the user separately approves their removal and the
affected builds, tests and programs have stopped. The next build takes longer
because it recreates needed artifacts. Use these commands to preview or remove
Cargo build files.

```text
cargo clean --target-dir target --dry-run
cargo clean --target-dir target
cargo clean --target-dir .agent/tmp/coverage-target
```

The last command removes the instrumented Cargo build cache. Coverage runs
remain in `.agent/tmp/coverage/`. Before removing files from `.agent/tmp`, preserve
necessary conclusions and the logs, reports or other files that support them
first. Resolve each exact candidate inside `.agent/tmp`. Exclude active work,
files that still need investigation and files with uncertain ownership.
Provide commands only for reviewed paths, such as
`Remove-Item -LiteralPath '<verified repository-relative directory>' -Recurse -Force`.
Run removal commands only when the user has authorized removal of those paths.
Keep the assessment in the conversation. It needs no report files, scheduled
jobs or hooks. If a scan fails, report which paths or sizes you could not verify.
Verification of the code change still stands if it was independently established.

## Preserve task outputs

Run collection after tests and any other processes writing outputs have
finished. Choose the task's ignored archive in the primary checkout. For a
dedicated task worktree, run this command from a checkout that will remain.

```text
python tools/artifacts/archive_task_outputs.py --worktree <task-checkout> --destination <primary-checkout>/.agent/task-archives/<selected-task-archive>/outputs
```

The tool copies ignored files from `.agent/tmp/verification`, `.agent/tmp/verify`,
`.agent/tmp/singlestep`, `.agent/tmp/coverage` and `benchmarks/results` in that
worktree. Use `--include <relative-path>` to select a custom output directory
such as `.agent/tmp/<task>` or an individual file. When scanning an included
directory, the tool rejects tracked files and files Git does not ignore. To
preserve an individual file such as a tracked task plan, pass its exact path
relative to the source checkout. The tool uses the file's current contents
regardless of whether Git tracks or ignores it.
If you need to preserve the approved version of a plan or snapshot, first
identify the version the engineer approved. Use the exact file path if that
version is still at the source, or record the Git commit that retains it.
Copy other selected inputs only from a source that still holds their required
version.

For work performed on the shared primary checkout, pass that checkout as
`--worktree` and use repeated `--include` options for the paths the task's
commands produced. Select the run's subdirectory when a directory holds outputs
from several runs.

```text
python tools/artifacts/archive_task_outputs.py --worktree <primary-checkout> --destination <primary-checkout>/.agent/task-archives/<selected-task-archive>/outputs --include .agent/tmp/verification/<run> --include benchmarks/results/<run>
```

To preserve one coverage run, pass `--include .agent/tmp/coverage/<run>` with
the directory name printed by the verifier. When `--results-dir` routed
command logs elsewhere, include the selected logs as well.

The tool skips archive directories in the primary checkout during discovery.
Reports already written to an archive stay at their existing paths. Include
an individual archived report to record its path in the result. The tool
keeps the source files, checks copied content and refuses linked paths. When
a destination exists, it can reuse an identical file or keep both versions at
separate paths. Inspect the reported destinations and include any missing custom
outputs. If a copy fails, keep the source and earlier copies, and resolve the
failure before removing the source files. You can run this command without
registering telemetry.
Use `--worktree`, `--destination` and any `--include` paths to identify
what gets archived.

[TA-WF-Main-close-task](../../.agents/skills/TA-WF-Main-close-task/SKILL.md) runs preservation
before the existing `tools/worktree/worktree.ps1` removal command.

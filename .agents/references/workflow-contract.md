# Skill result contract

The user chooses the outcome, the operations and any sequence of operations
through ordinary language or by naming skills. The main session uses the
routing and subagent settings in [AGENTS.md](../../AGENTS.md#user-selected-operations).
Work within the assigned scope and existing authorization. A result alone
triggers no other skill or lifecycle stage and grants no permission to commit,
merge, push or delete.

## Inputs and outputs

Agents hand off their results to the main session using a concise account
and an English JSON object following [the result schema](result.schema.json).
Keep the structured result available to tool consumers. When the engineer
requests a saved result, write it in English to the agreed path.

The main session reports the outcome, relevant checks and any failure or
unfinished work to the engineer in plain language, using their language.
Keep the reply consistent with the structured result and omit serialized JSON
from every engineer-facing reply. Link to an existing saved result for the
round when requested or useful. Include at most one clickable result link.
Save a result file only when the requested operation calls for one.

Required fields:

- `skill`: the name of the selected skill, for reporting only.
- `status`: `completed`, `partial`, `blocked` or `failed`.
- `summary`: what actually happened.
- `changed_paths`: repository-relative files changed by this operation.
- `checks`: actual commands and their `passed`, `failed`, `not_run` or
  `interrupted` status, summary and optional exit code.
- `findings`: concrete problems found within the assignment.
- `remaining_work`: unfinished work, missing inputs and decisions still needed.

Use empty arrays where appropriate. Completing an assessment means the assessor
finished the assignment. Include any problems the assessor found. Report a check
as passing only when it ran and passed. Give the relevant
file, behavior and consequence for each finding. Include useful output paths in
check summaries without inventing file hashes, candidate seals or execution
identities.

The structured result needs no matching Markdown file, automatic renderer,
validation command, round ledger or guidance record.
The schema defines the format and leaves verification of claims and selection
of the next step to the authorized work. Report missing inputs and stop the
work that depends on them. Apply a limit on rounds only if the requested
operation specifies one.

## Task status in the primary plan

The main session keeps operational status in the existing task plan under
`.agent/tasks/` in the primary checkout. Start a new plan with pending work and
add status to an older plan when next handling that task. Fit the record to the
plan and keep its task ID, approved scope, scenario IDs and unfinished work.
On resume, reconcile the working copy with the primary plan using current Git
state, evidence and decisions. Keep newer edits from either copy. Coordinate
overlapping writes with the other session, reread the current plan before
saving and reconcile any intervening changes. A repeated result must leave
newer evidence and decisions in place.

Update the plan when a commit, check, finding or decision changes the task's
status, including before reporting a partial failure. Record what changed,
which candidate and scope it affects, what it blocks and a durable pointer to
the evidence. Keep original finding IDs and failed attempts visible. Use Git
commits, archived report paths with sections, or the engineer's decision and
its scope recorded in the plan. Preserve evidence needed after temporary
reports disappear using [task record collection](../skills/TA-WF-Step-collect-task-records/SKILL.md).
For a shared review, each affected plan states its own blockers and points to
the relevant evidence in the common report.

- A confirmed fix names the correction and the check or review confirming it.
  Until then, record the correction as pending confirmation.
- A dismissal gives its basis. A deferral records the engineer's decision and
  remaining work. Record any decision to accept earlier evidence. Name the
  result, why it applies and what remains unverified.
- A skipped required check remains an evidence gap. Silence and a reviewer's
  completed status cannot settle an issue. Dismissing a finding leaves the
  actual check outcome as recorded.

When concluding that no in-scope changes remain, including in response to a
status question, reconcile the plan with the latest Git state, results and
decisions, then record the conclusion for the selected work before answering.
Report which corrections remain, what the required checks and reviews found,
which are still due, whether the task can be closed and whether publication was
confirmed. Identify missing evidence. The plan must answer these questions
without prior chat, temporary logs or JSON passed between agents. That update
belongs to the status request itself and grants no new delivery authority.

## Independent operations

### Vocabulary-only maintenance

Within authorized work, additions to the configured English word lists and
exact-file `file_words` allowances count as ordinary maintenance when the text
justifies them.
The current assignee may make them directly without a separate permission request
or a new assignment. This applies during ordinary work as well as a selected
language operation.

The change must consist only of adding valid words, required inflections or
necessary literal exceptions. Check what each entry means in the existing text
before adding it. A word can be correct even when the dictionary omits it.
Keep ordinary prose errors out of the lists. Changes to scanner logic, file discovery,
exclusions, patterns, gates, code or authored text are outside this exception.

After adding the entries, continue from the current selected stage. Do not start
or repeat a language scan, tests, builds, coverage, quality or documentation
checks, reviews, analysis or evidence validation because of the addition. A
request to add vocabulary needs no preliminary scan either. Do not count this
maintenance as a corrective pass or trigger another review round.

Accepting a word in context can resolve an unknown-word finding from a completed
scan. Keep the original scan outcome and report the added entry. State that the
scan did not run again. Existing checks of unchanged code or text still apply.
If the work also includes other changes, continue the steps those changes
require. Run an extra scan only if the user asks for one or a separate
authored-text change requires it.

Planning, implementation, review, verification and Git operations remain available
when selected. A selected compound skill includes its stated internal steps and
component operations. It does not invoke the next task stage automatically.
The user can authorize several stages in one request. At the end, record the
checks that ran and the work still due. Start a later stage only when the user
selected it.
Run selected checks with [Verify](../../tools/verify/README.md).
The [capture tools](../../tools/telemetry/README.md) support telemetry and
preservation of selected files in task archives.

### Workflow English checks

A workflow English check scans the full eligible working tree. A request to run
`verify.py check all` selects its English operation as part of the aggregate
checks. The main session uses the full report from that
invocation, including on exit zero, and completes the English operation
without a separate request. The operation corrects authorized text in context,
adds justified words or exact-file literal allowances, and applies validated
removals in the same round. Use the [Correct English procedure](../skills/TA-WF-Step-correct-english/SKILL.md). If the user asks for a report only, return findings and
entries that might be removable, leaving the inputs untouched.

### Validated vocabulary removals

Use the [vocabulary removal procedure](../skills/TA-WF-Step-optimize-english-vocabulary/SKILL.md#validate-and-apply-removals)
in the same language operation. Authorization covers exactly the batch
accepted by the read-only validator on fresh, complete repository evidence.
The accepted batch must preserve the same unknown words at the same source
occurrences. Recheck discovery and input contents before editing and repeat
validation when they change. Compare one full post-edit scan with the accepted
outcome. This maintenance requires no separate selection or emulator tests.
The [protected verification rules](protected-verification.md#protected-verification)
govern other removals and checker or policy changes.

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
Keep the structured result available to tool consumers. Save a result file only
when the requested operation calls for one. When the engineer requests one, use
the agreed path and write it in English.

The main session reports the outcome, relevant checks and any failure or
unfinished work to the engineer in plain language, using their language.
Keep the reply consistent with the structured result and omit serialized JSON
from every engineer-facing reply. Link to an existing saved result for the
round when requested or useful. Include at most one clickable result link.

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
The schema defines the format. The main session uses the selected skill to
decide whether the reported checks and findings satisfy its requirements and
whether the user selected another operation. If that decision needs an input
the assignment lacks, identify the input and stop the work that depends on it.
Apply a round limit only when the requested operation specifies one.

## Task status in the primary plan

The main session keeps operational status in the existing task plan under
`.agent/tasks/` in the primary checkout. Record the work still to do in a new
plan and add status to an older plan when next handling that task. Fit the record to the
plan and keep its task ID, approved scope, scenario IDs and unfinished work.
On resume, match the working copy and primary plan by task ID. Compare the
recorded checkout, branch, approved plan revision and scenarios with the work
on disk. Use current Git state, check and review results, and decisions to
record the last completed step and the next unfinished one. Keep newer edits
from either copy. Coordinate overlapping writes with the other session, reread
the primary plan before saving and reconcile intervening changes. Keep newer
results and decisions when recording a repeated result.

Update the plan when a commit, check, finding or decision changes the task's
status, including before reporting a partial failure. Record what changed,
which commit or working files it applies to, what it covers and which step
depends on it. Keep original finding IDs and failed attempts visible. Point to
the Git commit, report path and section, or the engineer's recorded decision and
the requirements it covers. Use
[task record collection](../skills/TA-WF-Step-collect-task-records/SKILL.md)
when the selected operation calls for preserving reports beyond the working
checkout. Record where to find the preserved copies.
For a shared review, each affected plan states its own blockers and points to
the relevant finding or result in the common report.

- A confirmed fix names the correction and the check or review that confirms
  the expected result on the corrected inputs. Until then, record which check
  or review still needs to confirm the correction.
- A dismissal gives its basis. A deferral records the engineer's decision and
  remaining work. Record any decision to accept an earlier result. Name the
  result, its original inputs and scope, and which differences could affect it.
  Explain why it still holds and identify any conclusion that needs another
  check or record.
- Record a skipped required check as skipped. Its required result is still
  missing. Silence and a reviewer's completed status cannot settle an issue.
  Dismissing a finding leaves the
  actual check outcome as recorded.

When concluding that no in-scope changes remain, including in response to a
status question, reconcile the plan with the latest Git state, results and
decisions before answering. Record what the required checks and reviews found,
which corrections or checks remain, and whether the task can be closed.
Identify any failed or missing checks, findings or decisions that prevent
closing it.
When Verify Master establishes readiness, record the full SHA and the check
and review results that cover that commit under its
[verified master commit procedure](../skills/TA-WF-Main-verify-master/SKILL.md#record-the-verified-master-commit).
When publication is selected, record the destination ref, observed SHA and
whether publication is confirmed. Confirmation requires an observation at the
verified commit and verification and authorization for the outgoing commits.
Record any later observation separately from the saved confirmation using the
[publication procedure](../skills/TA-WF-Main-close-task/references/local-integration.md#publish-the-selected-verified-commit).
The plan must answer these questions without prior chat, temporary logs or JSON
passed between agents. A status request authorizes this update to the plan.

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
checks, reviews, analysis or validation of prior results because of the addition.
A request to add vocabulary needs no preliminary scan either. Do not count this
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

A workflow English check scans all working-tree files that meet the scanner's
selection rules. A request to run `verify.py check all` selects its English
operation as part of the aggregate checks. The main session uses the full report from that
invocation, including on exit zero, and completes the English operation
without a separate request. The operation corrects authorized text in context,
adds justified words or exact-file literal allowances, and applies validated
removals in the same round. Use the [Correct English procedure](../skills/TA-WF-Step-correct-english/SKILL.md). If the user asks for a report only, return findings and
entries that might be removable, leaving the inputs untouched.

### Validated vocabulary removals

Use the [vocabulary removal procedure](../skills/TA-WF-Step-optimize-english-vocabulary/SKILL.md#validate-and-apply-removals)
in the same language operation. Authorization covers exactly the batch
accepted by the read-only validator using the complete current set of scan inputs.
The accepted batch must preserve the same unknown words at the same source
occurrences. Recheck discovery and input contents before editing and repeat
validation when they change. Compare one full post-edit scan with the accepted
outcome. This maintenance requires no separate selection or emulator tests.
The [protected verification rules](protected-verification.md#protected-verification)
govern other removals and checker or policy changes.

---
name: TA-WF-Step-correct-english
description: Scan every working-tree file the English checker includes, correct authorized English text, assess vocabulary in context and apply validated dictionary maintenance, or report findings only.
---

# Check English and maintain the vocabulary

Apply the [result contract](../../references/workflow-contract.md).

The main session uses this procedure for a requested or due English check.
A request to run `verify.py check all` includes this procedure as part of the
aggregate check. A named file can set the editing focus. Every workflow scan
reads all working-tree files the English checker includes, even when the task
changes none of those files.
Direct [vocabulary additions](../../references/workflow-contract.md#vocabulary-only-maintenance)
can proceed without a scan.

## Collect and read the full report

For `verify.py check all`, use the full report already produced by its English
step, including when a read-only runner supplies it. Keep the other checks'
results and failure handling. Refresh an affected check if an edit invalidates
its inputs.

For English checks outside that aggregate command, run the existing scanner
in the selected checkout.

```text
python tools/verify/verify.py check english
```

The scanner reads the current contents of tracked files and new files Git does
not ignore, subject to the scanner's exclusions such as `.agent/tasks/`.

Open the JSON report listed on the current run's `English scan report` line,
even if the command exits with code zero. Check whether the scan completed and
review any errors. Review the words the scanner did not recognize and the
dictionary entries it flags for possible removal. Check which files the scanner
could not assess for unused spelling exceptions and why. The report lists those
files and reasons under `deferred_owners`.

Use the [English scan report reference](../../../tools/verify/README.md#english-vocabulary)
to interpret the result. If the report is missing or invalid, or the scanner
reports an error, record the language assessment as incomplete.

## Assess findings in context

Read each `unknown_word` in its surrounding sentence, identifier or example.
Check unfamiliar technical terms against local definitions and API usage or
authoritative sources before deciding whether to correct them. Use the
[prose criteria](../../references/narrative-criteria.md) and preserve meaning
and document structure. For an explicit report-only request, return contextual
findings and candidate removals with their locations. Say what the scan and
inspection could establish, then stop.
Leave the working files and Git index untouched.

For corrective work, edit authorized text and preserve other authors' working
files and staged content, including in shared dictionary files. Report findings
outside the authorized edit scope.

- Correct clear spelling, non-English or awkward prose while preserving meaning.
  Avoid unrelated rewrites. Ordinary comments and prose remain editable.
- Preserve valid API names, register/bit names, quotations, test literals and
  persisted keys whose exact spelling matters. Do not rename a valid identifier
  merely to satisfy the dictionary. A local spelling correction to an internal
  identifier may update its callers only when behavior remains unchanged.
- Add verified reusable terms to the appropriate configured list under
  `tools/verify/check/english_words/`: programming, hardware, software or
  names. Include any required inflections. Keep valid technical wording
  instead of replacing it with an unnatural dictionary-friendly phrase.
- Use the scanner configuration's exact-file `file_words` entry for a necessary
  literal or deliberately invalid example confined to that file. Correct typos
  in ordinary prose. Assess each finding in context before deciding whether an
  exception is warranted, even when the scanner would accept a bulk addition.

Resolve clear cases directly. Bring the programmer unresolved questions about
meaning, terms you could not verify and choices that would alter behavior or an
external contract. For each issue, give the file, line, context, supporting
sources or observations and concrete options. Report file read and scanner
errors separately from vocabulary findings.

## Finish the language operation

Repeat the full scan after correcting authored text. If you need to assess
removals after editing the vocabulary, obtain a full report on the current
inputs before validating the batch. When the work ends with justified additions
alone, retain the original result and apply the shared maintenance rule.

If the current report contains removal candidates during corrective work, use
[Validate and apply removals](../TA-WF-Step-optimize-english-vocabulary/SKILL.md#validate-and-apply-removals)
in this operation. Report which entries you added, removed, kept or will
assess later. Include unresolved findings, including occurrences in unrelated files. An
unresolved word or a scan error leaves the language result incomplete. Describe
partial application or a post-edit mismatch using the actual edits and results.
Leave the edits unstaged. Changes to scanner logic, discovery, exclusions or
other policies follow [protected verification](../../references/protected-verification.md#protected-verification).

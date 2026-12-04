---
name: TA-WF-Step-measure-coverage
description: Collect one explicitly selected coverage measurement through the existing verifier and return its scope and limits.
---

# Measure the assigned coverage scope

Apply [the result contract](../../references/workflow-contract.md).
Give `TA-test-runner` the selected crate or workspace scope, the exact
candidate, the reason or trigger for measurement, the output location and the
execution conditions.

1. Confirm the selected scope and the availability of required tools and
   fixtures. Read the coverage command contract in the
   [verifier reference](../../../tools/verify/README.md).
   The ordinary coverage population excludes `test_runner`. Implement Task
   uses a whole-package or workspace coverage command for both test outcomes
   and measurement. Verify Master uses ordinary test commands.
   Keep separate measurements within the selected request or preparation scope. Wait
   until the implementation is stable unless the user expressly requests an
   earlier measurement or there is a diagnostic reason for one. Keep the
   candidate and execution conditions stable.
2. Execute the supplied selection using
   `python tools/verify/verify.py test coverage crate <name>` or the
   already selected `test coverage workspace` scope. Both choices use the same
   measurement operation. Audit and repair each require their own selection.
3. Report the run as described below.

## Report the coverage run

Give the caller the exact command and exit status, checkout and candidate,
working files and settings that could affect the measurement, measured
packages and suites, build target and
separate test and export outcomes. Point to the run directory and its
`coverage.json`, `summary.json` and `gaps.md` when complete. Identify partial
outputs and explain what failed or interrupted the run. Report any exclusions
and limits. Attribute retained results to the original run and explain why they
still apply.

In Implement Task, give the implementer the run details and reports to assess
changed behavior and assertions. The implementer opens that run's reports
directly, including when another package has run since. When only a shared
report location is available, preserve the needed files together or complete
the assessment before that location is reused.

Stop after measurement. Do not add tests, interpret uncovered code as an automatic
repair assignment, broaden the scope or launch a test audit.

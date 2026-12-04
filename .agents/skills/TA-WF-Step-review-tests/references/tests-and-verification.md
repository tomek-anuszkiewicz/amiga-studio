# Tests and observed verification

Apply the shared [testing criteria](../../../references/testing-criteria.md),
[verification change authorization](../../../references/protected-verification.md#protected-verification)
and [command reference](../../../../tools/verify/README.md).

- Identify which assertions check each selected behavior and interaction, and
  what supports the expected results independently of the code under test.
  Use the assertions to assess what a test protects. Executed lines and
  coverage percentages show what ran.
  Say which inputs the fixture supplies, which production components the test
  exercises and whether a hardware observation supports the expectation.
- Start with the requirements, scenarios, fixtures and assertions. Identify the
  wrong outcome that each relevant assertion would catch. Include existing
  tests of changed callers and distinguish pre-existing and changed gaps.
  Use coverage when expressly supplied for standalone assessment. Verify Master
  uses ordinary outcomes and gates with the source assessment.
- Check actual commands, exit statuses, scope and available outputs. A source
  review can establish what an assertion checks. Use the run's output to say
  whether the test or gate ran and what it found. Reconcile the two as results
  arrive. Use timing reports for execution time and verification results covering
  the selected candidate for readiness.
- Check approval for changes to architecture checks or policy, weakened
  assertions or gates, and changes to goldens and references. A specific
  approved contract change can authorize the ordinary test update that follows
  from it. A finding alone gives no such authorization.
- Do not claim intermediate commits, assembled behavior, hardware, platforms or
  performance were tested beyond the observations. For selected merge work,
  separately passing source branches do not prove the combined behavior.
- Before a worktree is removed, check that the
  [artifact tool](../../../../tools/artifacts/README.md) preserves useful local
  outputs before the worktree is removed. Check that a failed copy leaves the
  source work intact.

For Graphify changes, check that the project and reference graphs stay separate
and that each uses only its own sources. Check which ignore settings apply,
which graph supplies the query results, and whether the project refresh removes
older records from excluded inputs. Assess read-only behavior and actual graph
outputs. Production of reference graphs requires explicit selection. When the
engineer asks to close a task, refresh the project graph after the final checks
on master pass.
For PowerShell changes, use the focused
[result criteria](../../TA-write-powershell/references/acceptance.md).

Report concrete findings and explain what the inputs and results can establish.
Do not start other operations or require retired coordinator/checkpoint records. Telemetry/archive assessments use
their selected registration boundaries and source integrity checks independently.

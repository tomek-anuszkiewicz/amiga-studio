---
name: TA-WF-Step-implement-change
description: Implement an approved feature, refactor, repair or selected optimization with its tests, necessary documentation and focused verification.
---

# Implement the approved scope

`TA-implementer` carries out the steps below and applies [the result contract](../../references/workflow-contract.md).
Start with the approved change and test plans or explicitly assigned equivalent
requirements, the candidate, the write scope, the relevant specifications and
the focused checks. A repair may also include selected finding IDs and the
sources or observations behind them.
An optimization needs the selected candidate or a concrete account of how to
save work, the original baseline and the measurement scope. The main session
identifies whether the assignment comes from Implement Task, Verify Master
or a standalone request.

Apply [vocabulary-only maintenance](../../references/workflow-contract.md#vocabulary-only-maintenance)
to justified word-list and exact-file literal additions. They do not trigger this
operation's checks or repairs; continue the current assignment. Changes to code,
authored text or other verification configuration keep their normal requirements.

1. Read the shared [Rust best practices](../../references/rust-best-practices.md)
   for Rust changes and [egui best practices](../../references/egui-best-practices.md)
   for GUI changes. Read affected specifications, nearby implementations and agreed test
   scenarios. Follow the review standards for the code and tests the assignment
   affects. Read the criteria needed for your assignment.
   Apply [specification compliance](../../references/spec-compliance.md) to code and
   requirement changes. Record approved requirement changes before implementing
   them. For internal APIs, schemas or formats, apply
   [internal migrations](../../references/internal-migrations.md). Register mutation
   parameter changes use the [provisional modeling guidance](../../references/register-mutation-modeling.md).
   For test changes, apply the shared [testing criteria](../../references/testing-criteria.md).
   Converter changes follow their [technical/editorial testing scope](../../../tools/bootstrap/AGENTS.md#converter-testing).
   Check the linked design against the active plan, current code and existing
   tests. Reuse the design where it still applies. Distinguish the observations
   the plan calls for from results obtained by running the tests. Recheck any
   [protected-change approval](../../references/protected-verification.md#protected-verification)
   at the point of edit.
   For a defect, load [defect resolution](references/defect-resolution.md)
   and establish the original failure before changing behavior.
   For selected repairs or optimizations, apply the corresponding requirements
   below before editing, including any requirement to preserve the baseline.
2. Implement the assigned behavior and agreed tests, migrating affected internal
   callers completely. Preserve unrelated source files and staged versions, as
   well as protected references. Choose the fixtures and assertions that
   exercise agreed scenarios, subject to protected verification. Whenever you
   identify a new scenario, including from review or coverage, follow the
   [scenario approval procedure](../TA-WF-Step-design-tests/SKILL.md#scenario-approval).

   When implementing a plan, keep code edits within its approved scope. If a
   change would expand the approved scope or alter agreed behavior or acceptance
   criteria, tell the main session what would change, why it is needed and
   which approved work depends on it. The main session obtains explicit approval
   from the engineer and records it in the governing plan, when there is one,
   before the implementer starts the extra work. Continue independent approved
   work under the
   [scope approval rule](../../../AGENTS.md#approval-for-scope-changes).

   Update documentation needed to keep the selected change accurate in the same
   assignment. Apply shared [document/instruction ownership](../../references/information-hierarchy.md)
   and [Documentation Value](../../references/documentation-criteria.md#documentation-value),
   with the shared [prose and narrative criteria](../../references/narrative-criteria.md)
   appropriate to each updated document's genre.
   Apply the shared [Mermaid diagram criteria](../../references/documentation-criteria.md#mermaid-diagrams)
   to new or edited Mermaid diagrams.
   Add prose only when the change makes it necessary. Preserve independent
   requirements and source-backed knowledge. Update affected links, examples
   and metadata as needed.
   Honor an explicit documentation-preservation boundary and report required
   out-of-scope updates.
   When adding or extending a suite, check how its normal runner actually
   schedules individual cases. Use the existing runner that limits concurrent
   cases where supported. Mark cases that need to run in sequence and report
   unexpected sequential execution. Follow the shared criteria for test
   placement and isolation.

   In Implement Task and during Verify Master repairs, format Rust source and
   test edits after the last Rust edit of each pass, before inspecting the diff
   in point 3. This includes the initial implementation and each test-driven
   repair before handoff to the runner. On master, format each repair before
   its scoped commit, refreshed checks and follow-up review.

   Run `cargo fmt --all` from the Cargo workspace root when every write it
   would make is within scope. If it might touch unrelated work, first preview
   the differences with `cargo fmt --all -- --check`. Inspect every difference,
   including those in previously clean files and unrelated parts of task files.
   If any difference falls outside scope, apply only the separable task
   formatting suggestions by hand. Preserve the Git index and unrelated
   working-tree edits. Leave inseparable suggestions unapplied and report their
   locations and any unrelated differences that still affect the formatting gate.

   If the formatter cannot complete, read its diagnostic and inspect the
   working-tree diff for partial writes. Correct an in-scope cause and retry
   within the same pass. If the failure persists or the correction would exceed
   scope, report the cause, the affected edits and what still needs formatting.
   Report the remaining formatting failure as blocking implementation readiness.
3. Check affected implementation and tests, including unchanged files when the
   selected behavior or requirements affect them. Editorial changes alone do not
   require code changes. Run the assigned focused checks and review the diff
   against authorized scope.

   For each safeguard added in the diff and each change to execution timing,
   failure handling, or work on a frequently executed path, identify the
   approved requirement or scope decision it serves. Remove any work you added
   beyond the approved scope and raise the proposed change through the
   [scope approval rule](../../../AGENTS.md#approval-for-scope-changes).

   In [Implement Task](../TA-WF-Main-implement-task/SKILL.md), return the
   changed files and diff inspection to the main session for the designated
   runner. Assess the returned test outcomes and, when measured, the named
   coverage run under the
   [coverage criteria](../../references/testing-criteria.md#coverage-and-adequacy-assessment).
   Identify existing protection, affected assertions, meaningful gaps and any
   measurement limits. Report whether the tests passed and whether the
   coverage export succeeded.
   For an assigned test or coverage-guided repair, make the scoped change,
   format Rust edits and inspect the diff. The runner repeats the failed and
   affected selection. Assess the assertions and any final report on those inputs.
   When assigned the
   [final implementation checks](../TA-WF-Main-implement-task/SKILL.md#run-final-implementation-checks),
   run formatting and Clippy in the selected round and return both results.
   The main session coordinates the English operation in the same checkout.
   Other standalone gates, including `check web`, apply in standalone work
   and master repairs.
   In standalone work and master repairs, repeat the check that exposed the
   defect and the checks whose code, fixtures, targets or settings the repair
   affects. Run any focused checks needed to resolve outstanding concerns.
   Report which earlier results still apply and any unresolved check failures. Use
   `verify.py test python` for affected Python contracts and shared inputs.
   For master repairs select ordinary tests and due gates. Use
   `commit --no-coverage --ordinary-only` when the full profile is due. Coordinate the checks
   with the main session so the check results still apply after the round's
   English operation and scoped commits.
   To diagnose one Python test suite, name its directory. For GUI, workspace-manifest
   or browser-pipeline changes, include `python tools/verify/verify.py check web`.
   Coordinate with any designated runner to keep the candidate stable, avoid
   duplicate runs on the same inputs and isolate concurrent writable targets.
4. Return changes, actual checks, findings and remaining work to the main
   session under the shared result contract. Report any selected runs still
   due from the designated runner.

## Respond to native performance failures

When Verify Commit reports a failure, open its performance report and review
the completed cases. Use `native_slowdowns` to see which valid native
measurements were too slow. Decide whether the stored PGO profile could
explain the result. If it could, consider retraining
and rebuilding with the provisional profile. Use the
[targeted PGO recheck](../../../tools/verify/README.md#diagnose-a-native-pgo-slowdown)
to measure only the cases that were too slow. If they remain too slow, retain
the current profile and report both results to the engineer. If they recover,
use the separate full verification when the candidate needs commit acceptance.

## Selected repairs

For an active task, the main session selects problems to fix from the agents'
review reports. It assigns the repairs to `TA-implementer`. It gives the
implementer the ID of each problem and the exact path to the existing plan.
The plan is under `.agent/tasks/` in the main working copy of the Amiga
repository. The main session gives the implementer permission to update the
entries for those problems.

Read the sources or check results behind the selected finding and read the
criterion it cites. When there are no review IDs, use the directly assigned
defect. Confirm the original failure and its mechanism before editing.
Describe any unconfirmed causes as hypotheses. If a necessary input is missing,
report which reproduction or diagnosis it prevents. Repair only the selected
problem and the consumers and tests that need to change. Use the
[pruning procedure](references/pruning.md) for confirmed unused-code findings.
Corroborate a scanner hit before you delete code or its tests.

Use the reported failing test as the original reproduction when the recorded
command, inputs and observed result establish the failure. In Implement Task,
return the change and original reproduction to the designated runner for the
failed and affected tests.
In standalone and master repairs, repeat the original reproduction and
relevant focused regressions in coordination with the caller. Preserve
supplied finding IDs and report `repaired_pending_verification` until the
checks confirm the expected behavior. Keep unselected, deferred and unresolved
findings visible.

`TA-implementer` records its work on problems from the active task's review
reports. Update the existing plan entry for each assigned problem before
reporting back to the main session. Use that plan even if you changed the
code in another working copy. Keep the original description and history of
each problem. Record what changed and which checks ran. Include the results
and any checks or reviews still needed. Mark fixes that still need
confirmation as `repaired_pending_verification`. Reread the saved entries.
Give the main session the plan path and the IDs of the problems whose entries
you updated. The main session uses the entries to choose the next step.

## Selected optimizations

Read the [measurement contract](../TA-profile-emulation/references/optimization-criteria.md).
Check that the prior measurements and observations still apply. Before
editing, preserve the original source, baseline build and matching symbols. If a required measurement input
is missing, return that gap. Explain which repeated work the change removes, what
that work depends on, when updates take effect and why the remaining work
preserves behavior. Reject hidden backchannels,
scattered invalidation and parallel sources of truth.

Run focused correctness checks before comparable repeated unprofiled A/B timing.
Include active, idle and transitional cases and maintenance costs. Keep a
change when the measurements support its benefit, the checks confirm that it
preserves behavior and you can explain what keeps the change simple. Report
regressions, tradeoffs and inconclusive results. Remove only this experiment's rejected edits, preserving
unrelated and previously accepted work. Honor an explicit no-measurement
boundary and say that the performance benefit still needs measurement.

Update the selected `micro-optimizations.md` report. Compare the final accepted
combination directly with the original baseline.
Never add up the percentages from individual comparisons.
Further investigation needs a concrete approach within the existing scope and
any user-supplied limit. Do not select another candidate or launch broad profiling outside
the assignment. Ordinary implementation and repairs do not start performance measurements.

Stop at the assigned result or contract boundary. Do not begin coverage measurement,
broad review, an unrelated documentation audit, staging, commits or another skill.
Required unresolved gaps remain blockers; report them for an explicit next step.

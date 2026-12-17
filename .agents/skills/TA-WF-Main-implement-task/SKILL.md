---
name: TA-WF-Main-implement-task
description: Execute an approved plan, verify its archive registration, assess tests and coverage, and run final implementation checks.
---

# Execute the selected plan

The main session prepares the execution. For production changes,
`TA-implementer` implements the code and checks compilation before `TA-planner`
designs the affected tests. `TA-implementer` updates or writes the tests, and
`TA-test-runner` runs the selected checks. Use the
[subagent policy](../../../AGENTS.md#subagent-assignment-and-model-selection)
for each assignment. Apply the [result contract](../../references/workflow-contract.md).

## Prepare and assign the change

1. Identify the selected plan, task ID, approved revision and agreed scenarios.
   Inspect the current Git checkout, branch and existing worktrees. Establish
   the intended checkout and branch before writing. For a resume, use the
   recorded checkout and branch unless the engineer selected another location.
   Check the approved inputs and reconcile the plan copies. Follow the
   [task status rules](../../references/workflow-contract.md#task-status-in-the-primary-plan)
   to record the last completed step and the next unfinished one in the primary
   plan. Reuse approved scenarios, including attachments of older plans. Before
   dependent work, resolve any ambiguity that could change the implementation
   or verification and obtain any missing decisions about behavior.
2. Use [TA-WF-Step-register-execution](../TA-WF-Step-register-execution/SKILL.md)
   against the primary checkout, including when implementation will run
   elsewhere. Keep the plan's task ID and identify the actual initiating VS Code
   thread. Use the [capture guide](../../../tools/telemetry/README.md#register-or-resume-an-execution)
   to start an execution or verify the saved registration for the same open
   execution and thread. Retain the receipt with the verified archive path.
   Proceed to checkout preparation or implementation as soon as the registration
   is verified. Report a registration failure with the task and execution IDs.
3. For an isolated checkout that needs to be created, use
   [TA-WF-Step-start-plan](../TA-WF-Step-start-plan/SKILL.md) with the selected
   branch and base. The provisioning script copies the local assets. Place
   the selected plan and required inputs at their corresponding relative
   paths. In an authorized existing checkout, including primary `master`,
   use the governing plan in place. Transfer only missing required inputs
   and resolve conflicting copies before writing. On Windows, perform the
   [compiler cache step](../TA-WF-Step-start-plan/references/provisioning.md#prepare-the-windows-compiler-cache)
   in an existing checkout before assigning the work, including on resume. Start Plan
   performs this step for a newly provisioned checkout. Check the working
   plan against the approved inputs before sending it to the implementer. If preparation fails,
   report the obstacle and preserve any partial checkout.
4. In that checkout, assign [TA-WF-Step-implement-change](../TA-WF-Step-implement-change/SKILL.md)
   to `TA-implementer` with the plan, agreed scenarios, baseline, candidate,
   uncommitted changes that could affect implementation or verification, checkout,
   branch, relevant requirements, affected interactions, test scope and write
   scope. Use the same procedure in existing and newly provisioned checkouts.
5. Follow the [implementation order](../TA-WF-Step-implement-change/SKILL.md#implement-production-code-before-tests).
   When production changes are in scope, collect the production diff and
   compilation results for the affected targets. After they pass, assign
   [Design Tests](../TA-WF-Step-design-tests/SKILL.md) to `TA-planner`.
   The planner reviews affected assertions and checks approved scenarios and
   any earlier design against that implementation. Record the detailed design
   in the same primary plan and reconcile any working copy before the
   implementer uses it.
6. Assign the test edits from the resulting design to `TA-implementer` and
   collect the formatted, inspected diff and any necessary documentation.
   For an assignment with no production changes, use the applicable test-only
   or documentation-only steps in Implement Change.

When a subagent finishes an assignment, the main session records the result
and starts the next authorized step. Report intermediate results as progress
updates. End the implementation turn when the selected scope is complete,
the engineer requests a pause, or a concrete blocker prevents all remaining
authorized work.

<a id="run-the-applicable-tests"></a>

## Run the tests selected from the approved plan

1. Once the implementer returns the change and diff inspection, select the
   tests the approved plan calls for on the returned change and give their commands to
   `TA-test-runner`. Coordinate with the implementer so one run serves both
   assignments when it covers the same suite and inputs. For a selected browser
   interaction test, have the runner use a distribution built on those inputs.
   If the runner needs to build it, ask them to run `python tools/app.py browser build`.
   Run the interaction test to establish the browser outcome. For a whole
   ordinary Rust package with measurable changed behavior or a planned workspace
   run, use `python tools/verify/verify.py test coverage crate <name>` for one
   package or `test coverage workspace` for the workspace. Include dependent
   ordinary packages whose tests exercise affected callers. Use the normal entry
   point for a selected harness, Python suite or expressly filtered test. Explain when no
   executable test applies.
2. Collect the command, checkout, files and settings that could affect the
   results, test scope and actual test outcomes. From the
   [test runner's coverage results](../TA-WF-Step-measure-coverage/SKILL.md#report-the-coverage-run),
   record which packages and build target it measured, whether tests and export
   succeeded, and where the reports are in the run directory. Report
   interruptions, unrun cases and compiler diagnostics that prevented cases from
   starting. Keep the actual test outcome if coverage export fails. Complete
   the measurement once a usable report matches the inputs under assessment.
   If the selected scope allows recovery of a missing or out-of-date report,
   ask the runner to repeat the affected selection on stable inputs. Record
   the inputs used for each rerun or recovery.
3. Give the implementer the named coverage run, relevant outcomes and any
   failing observation with its expected result. The implementer compares the
   report with the requirements, changed behavior, callers and assertions under
   the [coverage criteria](../../references/testing-criteria.md#coverage-and-adequacy-assessment).
   The implementer records what the tests already protect and where they fall
   short, including what the suite should observe after removing behavior. As
   findings and repair results arrive, record them in the primary plan along
   with the gaps the task must address.
4. Group in-scope test failures and coverage-guided changes into at most two
   corrective passes. Use the
   [subagent policy](../../../AGENTS.md#subagent-assignment-and-model-selection)
   for each repair assignment. Give the implementer what the preceding attempt
   established and what still needs to be resolved. Follow the implementation
   order within each pass. For a production correction, repeat the affected
   production compilation checks and reconcile the design where it depends on
   the correction. The implementer formats Rust edits and inspects the diff
   before test execution.
   The runner repeats the failed and affected selection on the edited inputs,
   rebuilding required artifacts such as a browser distribution when those
   inputs change. The implementer inspects the final reports and assertions.
   When a commit performance report identifies native slowdowns, use
   [Respond to native performance failures](../TA-WF-Step-implement-change/SKILL.md#respond-to-native-performance-failures)
   to choose the next action.
   Reuse earlier results when changes to source, assertions, fixtures or build
   inputs leave their conclusions valid. Record why those results still describe
   the returned files. Proceed to final implementation checks when the selected
   tests pass and the required coverage reports and assessments are complete.
   If a failure, measurement or test protection gap remains unresolved, record
   its effect on the task and what result or scope decision is still needed.

## Run final implementation checks

1. In each round, run the full [Correct English](../TA-WF-Step-correct-english/SKILL.md)
   operation in the task checkout. The main session uses the scan report even
   when the scanner passes. Assess the findings, correct authorized text and
   handle vocabulary additions and removal candidates under that procedure.
   Then assign `TA-implementer` to run both checks below from the repository
   root on the resulting files. Collect the outcome of each operation.

   ```powershell
   python tools/verify/verify.py check formatting
   python tools/verify/verify.py check clippy
   ```

2. Stop when the English operation is complete with no unresolved findings
   and both checks pass. After a failed round, fix findings within the approved
   scope and repeat the round. Apply the formatting precautions in
   [Implement Change](../TA-WF-Step-implement-change/SKILL.md#implement-the-approved-scope).
   Stop after three rounds total, counting the first run, or earlier if there
   is no in-scope repair to check.
3. If a repair affects required test results or coverage reports, have
   `TA-test-runner` refresh the affected selection before returning the task.
   Use the existing test procedure for any resulting failures. If later edits
   affect the final check results, run another round within the same limit.
   Report any result that no longer applies to the returned files.
4. Record the commands, outcomes and remaining findings in the primary plan
   and implementation result. If the final checks end with unresolved findings,
   a failed check or missing required results or reports, report each issue
   and mark Implement Task incomplete. Stop the stages that depend on those results and
   identify any independently authorized work that can continue.
   Continue to the next authorized stage when the selected tests pass, the
   required coverage reports and assessments are complete, the English
   operation is complete with no unresolved findings, and formatting and Clippy
   pass on the returned files.
   Verify Master runs its own checks on the integrated files.

Aggregate profiles, other standalone gates, separate measurement and
independent review belong to other operations.

Return the changed paths, governing plan, checkout and branch, verified
registration path, test and coverage outcomes, assertion assessment, final
implementation check results, repairs and remaining work.
Leave the changes unstaged. Implementation results describe the checks
on the working files. Delivery and final verification require their own
authorization.

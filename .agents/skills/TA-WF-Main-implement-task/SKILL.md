---
name: TA-WF-Main-implement-task
description: Execute an approved plan, verify its archive registration and assess applicable tests and coverage with up to two corrective passes.
---

# Execute the selected plan

The main session prepares the execution, assigns implementation to
`TA-implementer` and assigns applicable tests to `TA-test-runner`. Use the
[subagent policy](../../../AGENTS.md#subagent-assignment-and-model-selection)
for each assignment. Apply the [result contract](../../references/workflow-contract.md).

## Prepare and assign the change

1. Identify the selected plan, task ID, approved revision and agreed scenarios.
   Inspect the current Git checkout, branch and existing worktrees. Establish
   the intended checkout and branch before writing. For a resume, use the
   recorded checkout and branch unless the engineer selected another location.
   Check approved inputs, reconcile plan copies and record the last completed
   and next unfinished steps in the primary plan.
   Reuse approved scenarios, including attachments of older plans. Resolve
   material ambiguities and missing behavior decisions before dependent work.
   [Task status](../../references/workflow-contract.md#task-status-in-the-primary-plan)
2. Use [TA-WF-Step-register-execution](../TA-WF-Step-register-execution/SKILL.md)
   against the primary checkout, including when implementation will run
   elsewhere. Keep the plan's task ID and identify the actual initiating VS Code
   thread. Use the [capture guide](../../../tools/workflow/capture/README.md#register-or-resume-an-execution)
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
   in an existing checkout before handoff, including on resume. Start Plan
   performs this step for a newly provisioned checkout. Check the working
   plan against the approved inputs before handoff. If preparation fails,
   report the obstacle and preserve any partial checkout.
4. In that checkout, assign [TA-WF-Step-implement-change](../TA-WF-Step-implement-change/SKILL.md)
   to `TA-implementer` with the plan, agreed scenarios, baseline, candidate,
   material pending inputs, checkout, branch, relevant requirements, affected
   interactions, test scope and write scope. The implementer writes the change,
   tests and necessary documentation, formats any Rust edits and inspects the diff.
   Use the same procedure in existing and newly provisioned checkouts.

## Run the applicable tests

1. Once the implementer returns the change and diff inspection, select the
   applicable tests from the approved plan and give their commands to
   `TA-test-runner`. Coordinate with the implementer to run each selected
   suite once on the same inputs. For a selected browser interaction test,
   have the runner use a distribution built on those inputs. Include
   `python tools/web.py build` in the assignment if the runner needs to build it.
   Run the interaction test to establish the browser outcome. For a whole
   ordinary Rust package with measurable changed behavior or a planned workspace
   run, use `python tools/verification/verify.py test coverage crate <name>` or
   `test coverage workspace` as applicable. Include dependent ordinary packages
   whose tests exercise affected callers. Use the normal entry point for a
   selected harness, Python suite or expressly filtered test. Explain when no
   executable test applies.
2. Collect the command, checkout, material inputs, test scope and actual test
   outcomes. For coverage, collect the packages, build target, test and export
   statuses and paths inside the run directory under the
   [coverage handoff](../TA-WF-Step-measure-coverage/SKILL.md#return-the-run-evidence).
   Report interruptions, unrun cases and compiler diagnostics that prevented
   cases from starting. Record a test pass separately from a failed export.
   That measurement remains incomplete until a usable report from matching
   inputs is available. If the missing or stale report can be recovered within
   the assignment, assign the runner the affected selection on stable inputs.
   Attribute reruns and recoveries to their own inputs.
3. Give the implementer the named coverage run, relevant outcomes and any
   failing observation with its expected result. The implementer compares the
   report with the requirements, changed behavior, callers and assertions under
   the [coverage criteria](../../references/testing-criteria.md#coverage-and-adequacy-assessment).
   They document existing protection and genuine gaps, including what the
   suite should observe after a behavior deletion. Record findings, required
   gaps and repair outcomes in the primary plan as they become known.
4. Group in-scope test failures and coverage-guided changes into at most two
   corrective passes. The implementer repairs the behavior or improves its
   tests, formats Rust edits and inspects the diff. The runner repeats the
   failed and affected selection on the edited inputs, rebuilding required
   artifacts such as a browser distribution when those inputs change. The
   implementer inspects the final reports and assertions. Retain other results
   while their inputs still apply. Finish when applicable tests pass and the
   required assessments are complete. Return unresolved failures, unavailable
   measurements or gaps at the limit, and work that requires a scope decision.

This stage uses the selected test commands and their same-run instrumentation.
English checks, separate measurement, independent reviewer assignments,
challenges, aggregate profiles and standalone gates belong to other operations.

Return the changed paths, governing plan, checkout and branch, verified
registration path, test and coverage outcomes, assertion assessment, repairs
and remaining work.
Leave the changes unstaged. Implementation results describe the checks
on the working files. Delivery and final verification require their own
authorization.

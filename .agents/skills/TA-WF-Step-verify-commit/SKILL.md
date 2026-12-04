---
name: TA-WF-Step-verify-commit
description: Run the selected commit verification profile and report actual checks without repairs, staging or commits.
---

# Run the selected commit profile

The main session runs the profile, or `TA-test-runner` runs it when assigned
independent execution.

Apply the [result contract](../../references/workflow-contract.md) and
[command reference](../../../tools/verify/README.md#completion-verification).
Use the selected checkout and requested verification scope, with an output
directory if requested.

1. Confirm that the required local tools and fixtures are available for the
   selected profile. If an input is missing, report its path or configuration
   and the checks that depend on it. Keep concurrent runs from writing to the
   same build or coverage outputs.
2. Run `python tools/verify/verify.py commit --no-coverage` for a full
   Verify Master round. For a standalone coverage-enabled profile, run
   `python tools/verify/verify.py commit`. Add `--results-dir <path>` when
   requested. Both forms select the same checks and tests. Verify Master runs
   the Rust tests in the ordinary build without measuring delivery coverage.
3. Give the main session the actual commands, exit status, test selection,
   output paths, failures and unrun checks. Identify working files the commands
   read that could affect the results so the main session can tell which
   candidate the results cover.

Stop after verification. The calling operation determines whether repairs,
review, Git operations or removal of selected task resources follow.

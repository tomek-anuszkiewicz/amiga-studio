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
2. Run `python tools/verify/verify.py commit` for the standalone profile.
   Use `--no-coverage` when the selected operation requires the ordinary Rust
   build. For a workflow that still owes reviews, repairs or additional
   checks, use `commit --ordinary-only --results-dir PATH` and report
   performance as pending. The calling workflow establishes that its due
   results describe the final candidate before requesting
   `commit --performance-only --results-dir PATH` with the same coverage
   selection. Confirm the performance verdict before reporting full success.
   Keep the required preparations and timing isolated from competing work.
   To recover eligible observations per case, use `--reuse-performance REPORT`
   on the final invocation and retain the original report with every outcome.
   Follow the [evidence requirements](../../../tools/verify/README.md#completion-verification).
3. Give the main session the actual commands, exit status, test selection,
   output paths, failures and unrun checks. Identify working files the commands
   read that could affect the results so the main session can tell which
   candidate the results cover.

Stop after verification. The calling operation determines whether repairs,
review, Git operations or removal of selected task resources follow.

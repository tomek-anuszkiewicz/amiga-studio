# Verification change authorization

## Protected Verification

Get explicit user approval before adding, changing or deleting architecture
tests, checker implementations or policy data. This includes
stricter checks, refactors that preserve behavior and changes to dependency
permissions, limits, exceptions or enforcement scope wherever they are stored.
Show the user the current constraint, the proposed diff, the reason and which
code would pass after the change. Follow the existing constraint until the user
approves the specific change. A general request to implement, refactor, fix tests
or commit leaves that decision open, even when manifests and documentation agree
with the change, checks pass or another agent approves.

Get the same explicit approval before weakening any other test or required gate.
This includes weakening expectations, tolerances, masks or exceptions, removing
or skipping assertions or cases, and reducing scope. Show what supports the
proposed change and explain which protection it would remove. A check that
appears obsolete still requires approval to weaken. Ordinary test maintenance
can update imports or fixtures for internal refactors when acceptance and
coverage are preserved, add meaningful tests and strengthen assertions.
An approved contract change can authorize the ordinary test update for that
specific requirement.

Justified English word-list additions and exact-file literal allowances are ordinary
[vocabulary-only maintenance](workflow-contract.md#vocabulary-only-maintenance),
including additions made during ordinary work. They need no separate approval or
follow-up checks. This exception does not cover scanner logic, discovery,
exclusions or other verification policy changes.

When a corrective English scan is due, including during a standalone operation
to remove vocabulary entries, apply only the batch accepted after validating
the complete current set of scan inputs under the
[vocabulary removal procedure](workflow-contract.md#validated-vocabulary-removals).
Confirm the result with the full post-edit comparison. A report-only request
supplies findings. Other vocabulary removals require approval of their concrete
diff.

## Reference Artifact Integrity

Reference traces, CSV baselines, cycle totals and SingleStep vectors are protected.
Change a reference only to correct a demonstrated error in it. Show which
source or observation establishes the root cause and supports the proposed
change. Obtain explicit user approval for that correction. For a hardware-derived
reference, also cite the exact manual sections or physical measurements that
support the correction. When reviewing relevant claims,
consult the [platform invariants](../../Obsidian/Amiga/Design/Platform%20Quirks%20and%20Invariants%20Catalog.md)
and validated test results.

For normalization or comparison masks in the harness, identify the observed
difference and why the affected comparison needs an exception. Limit the
condition to the demonstrated case, such as the exact exception frame and
fields. Report which observations an existing mask excludes. Follow the
procedures for defects and reference conflicts even when narrowing a mask.

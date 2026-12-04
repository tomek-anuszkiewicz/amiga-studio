# Diagnosing an isolated 68000 mismatch

Read the [CPU verification specification](../../Obsidian/Amiga/Design/Verification/CPU%20SingleStepTests.md)
and the requirements for the affected behavior. Reuse an isolated failing vector
if it gives enough information to diagnose the failure. Otherwise, use the
[verification command](../../tools/verify/README.md) below to reproduce the failure in the selected group or sample.

```text
python tools/verify/verify.py test runner singlestep case <filter> sample <count>
```

Use `full` only when the requested diagnosis covers the entire group or suite.
Report differences in final state, total instruction clocks and timed bus
callbacks separately. The final state records the results at the end of
execution. To determine when changes occurred, trace the relevant micro-steps,
prefetch, effective-address updates and condition codes. Distinguish CPU defects, harness
limits, approved overrides and specification conflicts. Report possible causes
as hypotheses when the checks leave them unconfirmed.

Preserve the command as run, the selected vectors, the mismatch records and the
limits of the diagnosis. A passing targeted run establishes the result for the
vectors it ran. Software-generated vectors exercise an isolated CPU fixture,
so results from that fixture leave production Amiga arbitration and physical
silicon behavior unverified. Diagnosis alone gives no authority to repair
source code, tests or references or to change expected results.

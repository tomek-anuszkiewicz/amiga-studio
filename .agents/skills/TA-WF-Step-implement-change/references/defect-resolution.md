# Defect reproduction and causal repair

Read this procedure before changing behavior to repair a suspected defect. The
assigned implementation and repair skills share it. Keep the operation and
scope of the current assignment.

1. Trace what happens to the data or state at the point of failure, including
   the clock phase if it matters. Reproduce the failure on the original code
   with a focused test, case, trace or measurement suited to the issue. You
   can use a reported test failure when its command, inputs and observed
   result establish the failure. Record what the reproduction shows and which
   proposed causes remain hypotheses.
2. Repair the mechanism you confirmed, within the assignment. Change a shared
   upstream mechanism only when you can show it causes the failure.
   Reuse its authoritative constants, types and helpers. Preserve unrelated work.
3. In Implement Task, give the designated runner the original reproduction or
   measurement and the tests affected by the repair. For a standalone or master
   repair, repeat the reproduction and run focused regressions for behavior that
   uses the changed mechanism. Keep a repeatable check suited to the defect
   under the [testing criteria](../../../references/testing-criteria.md).
   You may repair fixtures and assertions covered by the approved plan. If you
   discover scenarios beyond the agreed test plan, obtain the caller's
   decision before implementing them.
4. Review the final diff for technical necessity, duplicate mechanisms and complete
   caller migration. Report delivered changes, actual checks and unresolved limits.

Do not nudge coordinates, clock delays or beam offsets to fit a test, hardcode
one-artifact OCR substitutions, or special-case an opcode, address or filename to
hide the cause. Model the actual condition in the state machine or data model.
Never change goldens or timing references to manufacture a pass. Apply
[specification compliance](../../../references/spec-compliance.md), including
its separate exception for correcting provisional register mutation parameters
when test results, traces or timing analysis support the correction.

When a CPU vector differs from its expected result, also consult the
[CPU verification specification](../../../../Obsidian/Amiga/Design/Verification/CPU%20SingleStepTests.md).
Find focused commands and report locations in the
[verification reference](../../../../tools/verify/README.md).
Ordinary repairs stop before language scans, broad coverage, graph refresh,
batch preparation or milestone work. The assessor reports the need for a repair.
The caller assigns the repair to a writer before any edits.

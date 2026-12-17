# Repairing confirmed unused-code findings

Before deleting code or changing its visibility, identify the exact symbol
and check its callers, re-exports, conditional compilation, specification
obligations and external API use. Use text scanner hits to identify candidates. Check which callers can reach
the code and under which build configurations.
Retain host input APIs such as keyboard injection, game-port attachment and
disk insertion even when they have no current production callers. Keep their
Host I/O documentation clear.

Once you establish that the selected scaffolding is obsolete, remove its
production implementation and migrate remaining production callers. Retain
required behavior even when only tests exercise it. Follow the
[production compilation procedure](../SKILL.md#implement-production-code-before-tests)
for affected production targets.

After compilation passes, use the
[assertion review](../../TA-WF-Step-design-tests/SKILL.md#review-affected-assertions)
to preserve required behavior checks and identify checks that only exercised
the removed mechanism. Apply protected verification before those checks change.
Use the selected subsequent tests, including any external tests that exercise
the affected public API, to assess test callers. Report what each check showed.
Run the full verification procedure only when the user selects it.

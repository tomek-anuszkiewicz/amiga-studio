# Repairing confirmed unused-code findings

Before deleting code or changing its visibility, identify the exact symbol
and check its callers, re-exports, conditional compilation, specification
obligations and external API use. Use text scanner hits to identify candidates. Check which callers can reach
the code and under which build configurations.
Retain host input APIs such as keyboard injection, game-port attachment and
disk insertion even when they have no current production callers. Keep their
Host I/O documentation clear.

Once you establish that the selected scaffolding is obsolete, remove its
implementation and any assertions left without a purpose by that removal.
Migrate any remaining callers. Retain legitimate behavior even when only tests
exercise it. Follow the ordinary approval rules for protected architecture
changes or weaker verification.

Run `python tools/verify/verify.py check compile` for affected production
callers and the selected external tests that may need public API. After a
successful production build, use the selected external test results to assess
test callers. Report what the checks you
ran showed. Run the full verification procedure only when the user selects it.

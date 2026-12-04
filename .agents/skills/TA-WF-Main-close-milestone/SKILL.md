---
name: TA-WF-Main-close-milestone
description: Run milestone verification, remove completed roadmap work, compact its diary history, and report unusual word usage.
---

# Close the selected verified roadmap milestone

Apply the [result contract](../../references/workflow-contract.md).
Use the checkout and exact heading or item the user selected in
[ROADMAP.md](../../../ROADMAP.md). Confirm which requirements the user wants
to close and keep any unfinished requirements.

1. Read the selected roadmap section and the information about which work
   has finished. Identify any nested items that are ready to close and keep
   distinct unfinished work. Ask the user to clarify any ambiguous item or
   which work they intend to close.
2. Before starting verification, use the
   [milestone command reference](../../../tools/verify/README.md#completion-verification)
   to confirm that the local tools and fixtures are available for the full
   profile. Check that the web build toolchain is installed and that Playwright
   and a supported browser are available for the three headless integration
   suites. For the desktop and browser Game FPS comparisons, check the
   [Game measurement requirements](../../../tests/mixed_scene/README.md#run-the-fps-regression-cases).
   Confirm that the verified Kickstart 1.3 ROM is available and that you can keep
   the game window or browser tab in the foreground through warmup and timing
   with the required renderer, viewport and scale. On Windows, confirm the
   [floppy fixtures](../../../tests/apps/README.md), including the approved
   Vigilante baseline.

   Keep concurrent processes from writing to the same output paths. Run
   `python tools/verify/verify.py milestone`, adding `--results-dir <path>` when
   selected. Wait for Verify to exit, check its status and inspect the reports.
   If any required check fails, is interrupted or cannot run, leave the roadmap
   and diary in place. Report the check, the actual outcome or missing input,
   and which milestone work the failure leaves open. For each candidate unused
   public function, report the package, function, source location and report
   path. Tell the engineer to check callers and re-exports and remove confirmed
   unused code. For a failed probe, report the reason and any available log.
   The engineer directs repairs and commits. Rerun the full milestone profile
   after repairs before removing the roadmap item.
3. After all required checks pass for the selected work, remove its completed
   section under the criteria below, update affected numbering and references,
   and run `python tools/skills/check_roadmap.py`. Record its actual result and
   check the affected numbering and references separately.
4. Once verification succeeds and the selected scope is complete, consolidate
   the milestone's settled history using
   [TA-WF-Step-compact-diary](../TA-WF-Step-compact-diary/SKILL.md). The request
   to close the milestone also authorizes this step. Preserve unrelated and unfinished
   entries, unique decisions and the sources and results that support them.
   Report if you find no diary history for the selected milestone. If compaction or its checks fail,
   report which roadmap and diary edits and checks finished and where work
   remains.
5. After editing the roadmap and diary, use
   [TA-WF-Step-report-word-usage](../TA-WF-Step-report-word-usage/SKILL.md).
   Show the 20 highest-ranked words, assess their use in context and suggest
   words the report's static list could exclude. Report possible wording problems
   without rewriting documentation, updating word lists or setting a pass/fail
   threshold for word frequency. If the report is incomplete, say what remains
   and record the actual test, roadmap and diary outcomes.
6. Report which work you removed or kept and what verification and the roadmap
   check found. Include the diary changes and structure check results, the
   word-usage assessment and proposed exclusions, any newly discovered
   documentation directories and remaining issues.

Stop after verification, the roadmap edit, diary compaction and the word-usage
report. Do not add code review, implementation, commits, merge, push or worktree
removal to this stage.

## Roadmap removal criteria

Remove only the selected work that passed verification. Keep roadmap items in
place during ordinary documentation updates. A source edit or prepared artifact alone
is not a passing milestone test. Failed or unavailable tests leave the selected item
in place.

Remove verified completed scope completely, without completed tags, checkboxes,
strikethrough or historical capability summaries. Preserve distinct unfinished
requirements with concrete gates, priorities and dependencies. Update numbering,
references and assigned checkpoints. Record which work you removed or kept and
what supports that decision. Report the stage as closed only after the requested
work finishes. Include the checks that ran and any work still open.

The roadmap check verifies only that the root roadmap exists and contains no completed
`[x]` task checkboxes. Check any numbering and links affected by the removal.
Use the required verification results to decide whether the work can be closed.

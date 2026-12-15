# Review decisions

Use this register for decisions that apply to a recurring review claim. Give
each entry a stable ID and a searchable subject. State the claim, the facts
that must be true before dismissing it, and why those facts settle it. Link
the owning requirement where useful. Omit dates, conversation history and
verdicts on individual findings.

Use the shared [criteria for reporting findings](review-common.md#which-findings-to-report)
for general questions about future changes, external file edits and test gaps.
Keep repaired findings in their review reports. Match each project decision
below by its subject and conditions. Its owning requirement and
[protected verification](protected-verification.md#protected-verification)
take precedence.

## RD-001 Configured role defaults in environment inventories

Ignore findings demanding that environment inventories or telemetry also store
the agent role defaults (model and reasoning effort) or compare them per role.
The [capture requirement](../skills/TA-WF-Step-capture-environment/SKILL.md) uses
`governing_commit` to identify the revision. When the inventory records that
revision correctly, Git already provides the configuration.

## RD-002 Uncommitted changes during final verification

Uncommitted changes are normal input to final verification. The full commit
profile uses the same command selection in any Git state. To use its results
for a specific commit, compare the inputs each result depended on with that
commit.
Reuse an earlier result when the check's scope and inputs still support the
same conclusion for the selected commit after the latest edits. Verify any
affected result on inputs that support that commit. Suppose two scenarios
passed on an older browser package, and a later edit changes the
order of operations when restoring state while both video buffers are occupied.
Neither earlier scenario exercised that combination or the affected ordering.
Keep their results if the executed scenarios, assertions and dependencies
still apply. Repeating the same scenarios leaves the affected combination
uncovered. When asking for another run, identify the affected scenario or the
required result still missing. The selected profile still determines which
checks must run.
See the [criteria for reusing test results](testing-criteria.md#review-checks-and-results).

In a full English scan, if an ordinary directory occupies the
working-tree path of a regular file
in the Git index, scan the files in the replacement directory that meet the
scanner's selection rules. Validate vocabulary removals against that working
tree. Restoring the file changes the scan inputs.

## RD-003 Prepared and unchanged workflow environment

Assess task capture with its service configuration present and available.
If the configuration is unavailable for a capture operation, identify the
missing input. Assess archive copies with stable Git ignore rules and tracking
status and with each destination ignored and untracked, including an existing
file reused for an identical copy. Ordinary
[file preservation](../skills/TA-WF-Step-collect-task-records/SKILL.md)
can use the selected archive without capture service configuration.

## RD-004 Effects of changing workflow tools

When reviewing the automatic selection in `verify.py test python`, ignore
omitted tests caused by changes to workflow programs, their shared functions
or `.graphifyignore`. This includes tests of affected tools and later use of
their generated reports. The `commit` and `milestone` profiles still require
their defined suites. Also ignore obsolete columns, descriptions and links
that these changes leave in report templates, including those that appear in
a later invocation.

## RD-005 Filesystem links and path redirection

Review ordinary file paths across operating systems. Ignore findings that depend
on symbolic links, hard links, junctions or equivalent filesystem aliases or
redirection. Apply any explicit link-handling requirement in the assigned scope.

## RD-007 False positives in the unused public function scan

During review, ignore findings that the [public function scan](../../tools/verify/README.md#unused-rust-dependencies-and-public-functions)
lists functions with existing uses. The scan gives the implementer a list to
investigate. When assigned to remove unused functions, the implementer checks
callers, re-exports, conditional builds and external API obligations before
deciding which candidates are unused.

## RD-008 Simultaneous native Player instances

Omit review claims that require two native Player instances to run at the same
time unless the engineer explicitly selects a multi-instance scenario. Native
Player scenarios use a single instance by default. Keep the approved browser
duplicate-tab scenarios under the [scenario design criteria](testing-criteria.md#scenario-design).

## RD-009 Saves and test artifacts from earlier builds

Omit compatibility claims that depend on loading a save or using a test
artifact from an earlier build unless the engineer explicitly selects that
compatibility or migration. Use saves and test artifacts from the version under
test, keep same-version close-and-reopen coverage where persistence is
required, and report any failure from a required check. See the [scenario
design criteria](testing-criteria.md#scenario-design) and the [save migration
rule](../../AGENTS.md#shared-contract).

## RD-010 Command-specific tests for a full command queue

A full command queue alone gives no reason to repeat the same recovery test for
every command. Use one representative command when the expected recovery is
the same. Propose a separate test for a command such as `SwitchView` when the
combination has a command-specific outcome to verify. Keep any explicitly
required combinations. See the [scenario design criteria](testing-criteria.md#scenario-design).

## RD-011 Manual timing during fast view switches and step interruption

Omit proposed scenarios and review claims about fast view switches or step
interruption when they depend solely on the user timing a click or key press
to microsecond precision, for example clicking Pause before Step Line ends.
Apply the approved Design requirements to the behavior itself, including stops
reachable in ordinary use or exercised with programmatic control. See
[Controlling execution](../../Obsidian/Amiga/Design/Application/Debugger.md#controlling-execution)
for the requirements on pause, view switching and step interruption.

## RD-012 Native command queue acceptance after the Shutdown reply

Omit a finding based solely on the native command queue accepting a command
after the worker replies to `Shutdown` and before it terminates. Apply this
decision only when the worker exits without executing that command and the
application closes normally.

## RD-013 Guest disk writes during eject, replacement or restore

Omit findings based on a guest disk write overlapping a player request to
eject or replace a disk or load a save state. Apply this decision to outcomes
that depend on the order of the overlapping operations. For Quick Load, this
includes a write that starts while the emulator prepares the restore.

## RD-014 PAL and NTSC changes during emulation and disk reuse

Omit findings that depend on changing between PAL and NTSC during an active
emulation session, including a change caused by loading a save state. Also
omit findings that depend on writing a disk image in one standard and reading
it in the other, including across separate sessions.

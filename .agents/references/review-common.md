# Independent assessment

Use the assigned review skill and its criteria to inspect the selected files,
changes and affected interactions against approved requirements. The user
chooses the scope and which reviews to run. There is no mandatory set of review
areas or rounds.

Apply the [scenario scope](testing-criteria.md#scenario-design) when deciding
which failures or missing checks belong in the review.

For each finding, identify the delivered change that introduced, made reachable
or worsened the issue, or the approved requirement assigned to that change that
remains unmet. Keep unrelated pre-existing defects in separate optional
observations; they do not expand the assigned review or repair scope.

Run required checks and audits at their prescribed scope and report their actual
failures even when they concern unchanged files. The finding-scope rule does not
reduce those checks or turn a failed required check into a pass.

Use fresh context for an independent review. Report inherited author history or
missing inputs that limit independence. Read relevant source and requirements
before accepting an author's explanation. Reviewers report findings without
repairing code, tests or documentation or launching another reviewer.

Search the [review decisions register](review-decisions.md) by subject and owning
requirement. Apply an entry when the current behavior, triggering conditions and
consequence match the entry and its requirement still applies. Explain any
difference that changes the verdict. Assess each claim against the current
sources and observations. Finding IDs identify findings within their original
review. Reviewers and challengers may propose an entry or amendment in their
results. The main session can edit the register only within authorized write scope.

## Select the complete intended scope

Use the supplied commit range, diff or file list to identify the baseline and
the selected paths and hunks, including new files and proposed groups of
changes. Use `--no-renames` when selecting Git paths so both endpoints of a
rename appear. For an initial commit, inspect the intended candidate even if
`HEAD` does not exist. For integrated work, identify the delivered commit
range and any selected working changes, including merge resolutions. Review
the complete intended result in the selected checkout. If the baseline,
relevant working version, selected changes or merge result is unclear,
identify the missing input and which comparison it prevents.

When reviewing a candidate from the index, base the assessment on the selected
staged contents. Checks can still read files in the working checkout. If a
result depends on unrelated working files, identify the affected conclusion
and the result needed to verify it for the staged candidate. For previously
verified or published work, find the recorded commit, check and review results
and any observed remote ref in the primary plan or its surviving archive copy.
The plan provides these records without requiring a frozen baseline copy or
separate publication record.

Trace consequences through affected callers, dependencies, tests and
specifications, including unchanged files. Extend the inspection only to trace
a concrete dependency and record why. Keep a roadmap or milestone review
within the scope the engineer selected. Review a whole stage or the repository
only when the assignment includes it. For a selected stage, establish its full
scope and assess the modified subsystems and their interactions, including
affected unchanged code and documents. Name the missing scope if the
assignment omits it.

When the assigned review needs to select affected specifications, collect
`tracked_paths` from Design frontmatter. Normalize path separators and match
exact files or directory boundaries. For example, `crates/agnus` matches paths
under that directory and excludes `crates/agnus_extra`. Select every
intersecting specification, including for non-crate paths and deleted or
renamed owners. Include explicitly changed Design documents and requirements.
Report invalid mappings and unmapped changed crate code. Use relevant domain
references to resolve ownership and keep any unresolved ownership visible in
the report. Workspace or dependency changes select affected manifests and
[General Architecture](../../Obsidian/Amiga/Design/General%20Architecture.md).

Follow changed requirements into affected implementation and tests even when
those files have no diff. For rules or tooling changes without Design
mappings, inspect the directly affected instructions and consumers. Editorial
changes alone call for no implementation changes.

A static semantic check establishes what it is configured to compare. Reuse a
broader audit only when its inspected version, requirements and results cover
the selected scope. Record the original inputs and explain why the result
still applies despite the differences.

## Which findings to report

For a behavior defect, trace a supported action in the current code from its
caller or workflow step to the incorrect result. State what should happen,
what happens instead and who or what sees the difference. Cite the relevant
source and distinguish a result established from code from one observed in a
run. A rare failure qualifies when the current path can reach it. If an
explicit requirement covers the case, cite it and show where the change falls
short, even if no current caller exercises it.

Give particular attention to silent errors. For a test or check that can pass
with the wrong result, name the behavior it claims to verify, the incorrect
result it would accept and the input or assertion that allows it. For an
incomplete report, identify what is missing and how a reader could miss it.
Check whether another required check already detects the same error.

A probe establishes what happens under the conditions it supplies. Omit a
claim that depends solely on a future code change, an unsupported call or a
departure from the normal procedure. This includes a user manually changing
files or directories outside the application during an active operation,
unless handling that change is required. When a future edit or missed
maintenance would already cause a required check to fail visibly, the check
provides the expected protection. Report a present gap if the required checks
could accept a wrong result for supported use.

## Review after correction

[Vocabulary-only maintenance](workflow-contract.md#vocabulary-only-maintenance)
leaves the current review and corrective pass in place. Continue the assessment
of other changes without starting another review, challenge or check solely for
the dictionary addition.

Recheck selected findings against the actual correction and its affected callers.
Use prior results only where the original inputs and scope support the current
conclusion. In Verify Master, compare with the most recent review that covered
the affected scope. Trace changes in source, callers, assertions, fixtures,
reference data, build targets,
shared build inputs and gate policy. An unchanged test may protect a different
set of interactions after its caller or fixture changes. For each earlier
result you reuse, record its original inputs and scope, the relevant differences
and why they leave the conclusion valid. If you cannot establish what the
earlier review covered, recover its scope or reassess the wider affected change.
If a needed result is missing or stale, name the check, input or observation
still needed to confirm the correction.
The [master procedure](../skills/TA-WF-Main-verify-master/SKILL.md#review-challenge-and-repair)
applies this to either corrective pass.
Identify parts of the scope you did not inspect and explain what remains
uncertain.
The review requires no report hashes, reservations, candidate seals, round manifests
or human-checkpoint tokens.

Return the scoped verdict, findings and actual checks in text and JSON under the
[result contract](workflow-contract.md). A completed review may request changes.
If a verdict depends on a required check or observation the reviewer lacks,
name it and hold that conclusion until the check result or observation is
available. If a repair would change an approved requirement, weaken a
protected check or exceed the assigned scope, identify the decision the user
needs to make. The main session reports suggestions to the user.

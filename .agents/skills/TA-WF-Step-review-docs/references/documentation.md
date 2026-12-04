# Specifications, documentation and governance

## Compare requirements, implementation and sources

Follow each changed requirement through the affected code and tests, including
files that have no diff. Then trace the documentation's claims back to the
approved requirements, implementation, tests and sources that establish
hardware behavior. Apply the [documentation criteria](../../../references/documentation-criteria.md)
to check that the prose retains approved requirements, source-confirmed
hardware knowledge, unique reasoning and where that knowledge came from,
even when the code already makes the behavior clear.

Use the [specification compliance guidance](../../../references/spec-compliance.md)
to explain whether a finding concerns a compatible addition, an unsupported
claim, an unmet requirement or a conflict with the approved specification.
Say whether a proposed correction changes what the system is required to do
or updates the description of an existing requirement.

Use the Design audit in the review procedure to inspect links and metadata.
For other required audits, use the supplied results and report what they
covered. Leave reruns to the operation that owns the audit.

## Read from the intended reader's perspective

Apply the [shared prose and narrative criteria](../../../references/narrative-criteria.md)
for the document's purpose.

## Follow changed procedures through their callers

Trace a realistic invocation of the procedure to identify what starts it,
where it stops and what still calls it. To identify the document that owns the
procedure, use the [rules on document and instruction ownership](../../../references/information-hierarchy.md).
Check that each remaining operational requirement has one authoritative owner
and that active callers have stopped invoking removed commands.

Assess the procedure for the user-selected operation and its shared result
format. Transition matrices, fixed review lists and lifecycle records are
optional. Check whether the change requires any diary, roadmap or milestone
work. If changed criteria, sources or results affect another reviewer,
describe the effect in your findings.

Report needed additions and repairs. Document edits, indexing, unrelated
audits and other skills require their own selection.

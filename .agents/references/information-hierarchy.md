# Document and instruction ownership

- Root [AGENTS.md](../../AGENTS.md) defines the shared rules for scope,
  authorization, preservation, evidence, language and portability. It identifies
  relevant technical requirements and explains how to choose skills, delegate
  work and select models and reasoning effort based on the user's request and
  authorized scope.
- Shared references define applicable technical requirements. Specifications
  govern approved behavior and architecture. Review references define the detailed
  standards for results, including naming, cohesion, test adequacy and narrative.
  The standards apply even if the author has not read those references.
- The user selects outcomes and scope through ordinary language or named skills.
  The main session applies root routing instructions to select the matching skill
  and executor. The skill states how the selected operation runs and where it
  ends. A reference or a finding gives no authority to start a later stage.
  Tools and checkers define what they run, the formats they use and the
  conditions for passing.
- Keep one authoritative home per requirement, criterion or procedure. Update
  incoming links and directly affected criteria when changing that requirement.
  When moving instructions, retain each exception and preserve the earliest point
  when each rule takes effect. General advice the reader already knows can be
  left out.
- Reader-facing `docs/` explains the project and provides useful entry points.
  Keep operating procedures with their tools or skills and history in the diary
  or Git. Use the [criteria for retaining requirements, evidence and rationale](documentation-criteria.md#documentation-value)
  without imposing a deletion quota.
- Do not create duplicate operation registries or forwarding rule files. Read only
  material relevant to the requested work. Reviewers use the criteria for their
  own area and the relevant requirements in a fresh context without the author's
  conversation or assignments from other review areas.
- When changing instructions or governance, assess affected review criteria as
  part of the same change. Unaffected areas of review need no cosmetic edits.
  Report what the checks actually enforce and their runtime limits. Their names
  alone give no evidence of semantic coverage.

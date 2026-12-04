# Document and instruction ownership

- Root [AGENTS.md](../../AGENTS.md) defines the shared rules for scope,
  authorization, preservation, use of sources and checks, language and portability.
  It identifies relevant technical requirements and explains how to choose skills, delegate
  work and select models and reasoning effort based on the user's request and
  authorized scope.
- Use the approved Design specification for behavior and architecture. Use the
  shared technical references for their assigned constraints and the review
  references for criteria such as naming, cohesion, test adequacy and narrative.
  The standards apply even if the author has not read those references.
- The user selects outcomes and scope through ordinary language or named skills.
  The main session uses AGENTS.md to select the matching skill and executor.
  The skill states how the selected operation runs and where it ends. Start a
  later stage only when the user selected it. Inspect the tool or checker to
  determine what it actually runs, which formats it uses and which conditions
  it enforces. Use the owning requirements to judge whether that enforcement
  is sufficient.
- When changing a requirement, criterion or procedure, the author edits it in
  its authoritative home and updates affected criteria and the links readers
  use to find it. When moving a rule, keep its exceptions and make it available
  from the first step where it affects a decision.
- Reader-facing `docs/` explains the project and provides useful entry points.
  Keep operating procedures with their tools or skills and history in the diary
  or Git. Follow the [documentation criteria](documentation-criteria.md#documentation-value)
  to keep requirements, decisions, the reasons for them and the records that
  support them. Apply no deletion quota.
- Do not create duplicate operation registries or forwarding rule files. Read only
  material relevant to the requested work. Reviewers use the criteria for their
  own area and the relevant requirements in a fresh context without the author's
  conversation or assignments from other review areas.
- When changing instructions or governance, the author checks whether the
  affected review criteria still apply at the point they are used. Inspect
  what a check compares before claiming it covers a requirement. Report the
  inputs it uses and any part of the behavior it leaves unverified.

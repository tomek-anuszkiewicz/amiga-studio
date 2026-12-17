# Internal migrations

Apply to selected implementation, documentation updates and architecture review
involving internal APIs, schemas, configuration, generated formats or snapshots.
The [configuration specification](../../Obsidian/Amiga/Design/Configuration.md) and
[save format](../../Obsidian/Amiga/Design/Application/SaveState.md) define behavior
and ownership.

Internal APIs, schemas, configuration and generated formats have no default
backward-compatibility requirement. Update all affected workspace consumers in
the same change.
Update production callers and imports and remove replaced code, aliases,
forwarders, re-exports, duplicate namespaces and legacy fallbacks in the
production assignment. Check that the affected production targets compile,
then review and migrate affected tests and fixtures. Follow the
[implementation order](../skills/TA-WF-Step-implement-change/SKILL.md#implement-production-code-before-tests).
Deliver both parts of the migration together. Introduce migrations, adapters,
deprecated interfaces or parallel implementations only for a compatibility
requirement that applies to the change. Until first release, snapshots need
no backward compatibility. Preserve compatibility only for an explicit request or
a documented external contract.

Preserve external specifications and user data. Explain the effect and obtain
the user's direction before removing support for an external format or deleting
user data that cannot be recreated. Before reporting the migration as finished,
search the active code and tests for references to the symbols and mechanisms
you replaced. Assess each remaining reference and run the relevant checks.
Before an authorized commit, also reconcile documentation, instructions and executable
examples. Identify unavailable capabilities in historical accounts and state
prerequisites for future work. Honor an explicit request to preserve documentation
and report any updates still needed. Use the [architecture criteria](architecture-criteria.md) to
assess how responsibilities are grouped and which items are visible to callers.

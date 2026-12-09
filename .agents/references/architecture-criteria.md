# Architecture result criteria

This reference defines the standards for manual architecture and code-quality
review. Apply them to the assigned source and the interactions it affects. Use
existing Clippy and architecture check results where their source, build
configuration and checker policy cover the review.
Report findings and leave repairs to a separate assignment. The
[Rust best practices](rust-best-practices.md) and
[workspace layout](../../Obsidian/Amiga/Design/General%20Architecture.md#workspace-layout)
set the shared constraints.

## Named numeric values

- Production logic uses semantic names or existing semantic types for register
  flags, masks, shifts, encoded modes, hardware addresses, timing values and domain
  limits, even when used once. Comments and hexadecimal/binary spelling are not
  semantic names. Lookup tables do not exempt encoded hardware values.
- Name a constant for what it represents. Use `MASK_CRB_INPUT_MODE` for the CRB
  input-mode mask and avoid `MASK_03`. Reuse authoritative definitions in the
  nearest owning module. Equal numbers with different meanings can use distinct
  constants.
- Use `REGISTER_` for addresses, offsets and selectors. Use `BIT_` for individual
  flags and bit positions. Use `MASK_` for masks that select, clear or preserve
  fields or groups. Use these prefixes even inside a dedicated namespace, such as
  `REGISTER_CRA`, `BIT_CONTROL_START`, `BIT_CRB_INPUT_MODE_SHIFT` and
  `MASK_CRB_INPUT_MODE`. For encoded modes, timing values and limits, choose a
  name that explains what the value represents.
- Use literals for comparisons with zero, increments by one, ordinary indexing
  and explicit truncation to a byte or word. A register flag or
  encoded mode valued `0` or `1` is not covered by this exception.
- Test inputs and expected values may use literal hardware encodings to verify
  the contract independently. Never replace an independent expected encoding with
  the implementation constant in a way that hides an incorrect definition.

## Cohesion and complete migrations

Group production Rust code in files by the behavior it implements. Follow the
organization of the affected implementation block and put independent
responsibilities in separate files even below the size limit. You can keep
serializable state apart from heavy simulation when each part has a coherent
purpose. Tests remain outside `src/`.

Check the placement of affected crates, modules, files and individual
functions against what they do. Use the approved Design specifications and
trace the implementation and its callers to identify the owner. When a
responsibility or data format moves, recheck the related code for functions
or files that still sit with the former owner.

When an existing crate or module already owns the work, name it in the
finding and identify the functions or files that belong there. For an
authorized migration, check that the move to that owner is limited to the
relevant functions or files, that affected callers and tests are updated as
needed, and that the destination becomes the sole owner. A new crate needs
a current responsibility that cannot fit within the existing owners.
Preserve documented ownership and follow the
[protected-verification approval rules](protected-verification.md#protected-verification)
when a move requires changing a protected dependency boundary.

A cohesive file usually stays below 600 lines. At 600–800 lines, review the
responsibilities the file contains. The checker enforces an 800-line limit
unless a registered exception applies.
Static dispatch/LUT tables, indivisible linear instruction decoders and hardware
state machines may justify exceptions. Adding or removing an exception requires
[protected-verification approval](protected-verification.md#protected-verification),
including stale exceptions for deleted files or files reduced to 800 lines or fewer.
Assess touched modules; do not expand the task to unrelated large files. Source
limits do not apply to documentation or reference manuals.

Inspect affected callers, exports and tests for replaced mechanisms, stale aliases,
forwarders, wrappers, duplicate definitions and hypothetical compatibility paths.
Use the [internal migration contract](internal-migrations.md) to check that the
migration is complete. Prefer simple local mechanisms. Require a concrete need
before adding an abstraction or duplicating ownership.

## Source file names and ownership

For each affected file, compare its implementation with what its name and
module path tell the reader. Together they should identify what the file does
and, where relevant, which side it belongs to and which target it serves.
For example, `host_owner.rs` suggests ownership on the application side and
would mislead a reader if its main job were to run the emulated machine.

- Use `host` for the main application and its supporting services. Use
  `emulator` for code that owns or runs the emulated machine, including code
  in a worker. Reserve `guest` for software running inside the emulated
  machine or behavior exposed to that software.
- Use `browser` and `native` for deployment targets. A browser build includes
  both application-side code and emulator code that runs in a Web Worker.
- Keep each side's implementation in separate files. A file can define a
  shared protocol or connect components at an entry point when its name and
  path make that boundary role clear.
- When both targets implement the same responsibility or both sides implement
  ends of the same interface, prefer sibling names and paths that make their
  corresponding roles easy to find. Create a counterpart only when it has a
  responsibility of its own. Keep behavior shared when a separate copy would
  serve only to preserve symmetry.

## GUI layout ownership

Start at [`layout/`](../../crates/gui/src/layout/) and find the composition for
each affected view. Follow its visible tabs, panels and dialogs to the
renderers beneath that view. If the route leaves the view's directory, check
whether the destination draws a widget genuinely shared by its current callers
or performs a non-rendering operation for its behavioral owner.

Check any common widget against its actual callers and the presentation and
interaction they share. Game and Developer Studio each own their screen,
texture, toolbar and palette. The [egui rules for view ownership](egui-best-practices.md#visible-view-ownership)
apply even when their outputs look alike.

## Visibility, reachability and accessors

Treat text scanner results as leads. Before calling code dead, check which
symbol the scanner found, which production and test callers use it, and how
re-exports and conditional compilation affect its visibility and use. Check any
external API obligations and specification requirements as well. In a library,
`pub` can hide reachability warnings. Use `pub(crate)` for callers within the
crate in the usual case, keep items private for callers within the same file,
and expose internal submodules only as needed.

Test-only references do not establish obsolete code. Retain intentional Host I/O
and debugger boundaries, such as input injection and disk insertion, and document
their purpose. Propose removal only for confirmed superseded scaffolding and its
orphaned tests. A successful production build alone does not check integration-test
callers. In the review report, distinguish confirmed issues from scanner
candidates you rejected.

- Ordinary getters match the field name without `get_`, using `const fn` where
  supported and returning the value or a borrow for non-Copy state.
- Boolean getters use `is_`, or natural existing `has_` / `can_` prefixes. Do not
  duplicate a field's existing `is_` prefix.
- Setters use `set_<field>` and `const fn` where supported.
- Buffer/sequence views use borrowed slices, not `&Vec<T>` / `&mut Vec<T>`;
  string inputs use `&str`, not `&String`. Assess actual semantics before applying
  scanner suggestions.

## Readability, inlining and automated checks

Assess whether names convey meaning, responsibilities fit together and the
control flow is clear. This assessment uses no operator count. Preserve lazy
short-circuiting, evaluation order, side effects and hardware timing. Make it
possible to trace branches to registers, signals and clock phases. Put a concise
hardware explanation beside code for silicon states whose purpose is unclear.

Use `inline(always)` for ultra-hot ALU/CCR helpers and CPU register accessors,
`inline` for small public accessors and cross-crate forwarders, and `inline(never)`
for cold exception/trap handlers. Do not force-inline large control-flow functions
(roughly over 15–20 lines) or indirect dispatch-table targets. Preserve configured
ALU/CCR/exception checks; performance conclusions require comparable measurement.

For claims about enforcement, identify the compiler, Clippy rule or architecture
check and what it checks in the selected build or checkout. Use source review
to assess requirements the checks do not cover. Preserve the fatal-helper exception,
host threading permissions, macro/const-generic prohibitions, external test layout,
path privacy and current dependency/line-limit data. No passing gate grants approval
to change protected policy. Use existing diagnostics that cover the claim. If a
result is missing or its inputs changed, report the gap rather than rerunning
checks solely for this assessment.

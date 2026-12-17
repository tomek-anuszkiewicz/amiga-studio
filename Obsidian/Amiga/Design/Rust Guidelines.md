---
title: "Amiga 500 Rust Engineering Guidelines & Best Practices"
aliases: ["Rust Guidelines", "Engineering Guidelines", "Rust Best Practices"]
tags: ["amiga", "design", "rust", "guidelines", "standards"]
category: "Design"
subsystem: "general"
status: "active"
created: 2026-09-10
updated: 2026-12-17
related: ["[General Architecture.md](General%20Architecture.md)", "[egui best practices](../../../.agents/references/egui-best-practices.md)", "[PowerShell tooling skill](../../../.agents/skills/TA-write-powershell/SKILL.md)"]
---

# Reasons for the Rust Guidelines

This note explains why the project uses these engineering practices. For the
maintained requirements, including limits, crate lists and verification
commands, see the [Rust best practices](../../../.agents/references/rust-best-practices.md), [workspace layout](General%20Architecture.md#workspace-layout),
[architecture review criteria](../../../.agents/references/architecture-criteria.md) and [testing criteria](../../../.agents/references/testing-criteria.md).

## Keep execution paths concrete

With explicit functions and direct calls, a developer can follow a call in the
IDE and see which hardware phase it represents. Custom macros obscure that
connection and complicate compiler diagnostics. Const-generic instruction
handlers also make it harder to follow the path for a specific operand size and
addressing mode. The project uses specialized functions and static dispatch
where its specifications and practices require them.

## Preserve guest semantics on the host

Guest arithmetic wraps, and the emulator handles guest faults as emulated
exceptions. The emulator must preserve these guest semantics regardless of
Rust's debug overflow behavior. The project reserves its shared fatal helper
for failures of internal invariants. The [host component that owns the machine](Application/GUI.md#input-and-output)
terminates it when such a failure occurs.

Guest memory is big-endian. Explicit byte conversion shows where an operation
crosses that boundary. For some raw operations, including bitwise logic and
unchanged byte copies, reversing the byte order before or after the operation
gives the same result. The exception is limited to such operations. Host-endian
pointer casts and treating arithmetic values as raw byte streams are outside
that exception.

## Organize by responsibility

Keep the code for one responsibility together even when it uses several types.
The debugger keeps [breakpoint definitions, condition evaluation and hit testing](../../../crates/debugger/src/breakpoints.rs)
together. Giving each type its own file would split that capability while
leaving the responsibility the same.

The [architecture](General%20Architecture.md) describes which subsystem owns each responsibility.

Specifications and shared practices govern dependency permissions, required
module layout, constraints on frequently executed code and when verification
runs. Architecture review defines the detailed criteria for cohesion,
visibility and numeric naming. The configured checkers enforce rules they
can verify automatically. Each criterion still applies if it moves to
another document.

Let the Rust compiler decide which functions to inline. Keep project Rust
source free of attributes that direct inlining.

## References

- [General Architecture](General%20Architecture.md) documents system boundaries and subsystem specifications.
- The [architecture checker](../../../tools/verify/check/check_architecture.py) checks rules such as allowed crate dependencies and source file length.
  The owning policies and behavioral tests still apply after the checker passes.
- For host presentation and interaction, see the
  [egui best practices](../../../.agents/references/egui-best-practices.md).

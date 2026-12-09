---
title: "Amiga 500 Debugger"
aliases: ["Debugger", "Disassembler", "Inspection Engine"]
tags: ["amiga", "design", "debugger", "disassembler", "tracing"]
category: "Design"
subsystem: "debugger"
status: "active"
created: 2026-09-05
updated: 2026-12-09
related: ["[General Architecture.md](../General%20Architecture.md)", "[Machine Loop.md](../Machine%20Loop.md)", "[GUI.md](GUI.md)", "[CPU Motorola M68000.md](../CPU%20Motorola%20M68000.md)"]
tracked_paths:
  - "crates/debugger"
  - "crates/disassembler"
---
# Amiga 500 Debugger

Open Developer Studio in the native application to pause the emulated
machine, inspect its state and follow an M68000 program as it executes. When
you switch between Game View and Developer Studio, the native app continues to
use the same emulated machine. The browser application builds the Player and
its worker without the debugger. [Machine loop](../Machine%20Loop.md) · [GUI](GUI.md)

Studio sends execution commands to the live machine. For diagnostics without
a window, `DebuggerSession` owns a separate machine and offers the same
execution controls. In both cases, inspection reads the machine's state
without advancing emulation. Return to Game View to browse the current game's
saved progress.

The [Developer Studio GUI](GUI.md) presents the machine's registers, memory,
disassembly, breakpoints and history. The application boots media with
Kickstart. Direct loading of standalone guest programs is part of test setup.
The fixture writes the program bytes into emulated memory and can prepare the
CPU to execute them. [Debugger binary fixture](../../../../crates/debugger/tests/support/binary_fixture.rs)

## Controlling execution

Run advances execution continuously. An ordinary pause finishes the current
video field, or stops immediately if the field is already complete. The
debugger uses Denise's frame counter to detect the boundary, which can occur
partway through a CPU instruction. Step Frame advances to the next completed
field through the same bounded execution path as Run. In interlace, one step
completes one field of a two-field picture. Step Line advances to the next
natural Agnus raster-line rollover and can stop within an
instruction. A guest write to the vertical position alone does not complete
that step. An enabled breakpoint stops before the instruction at its
address. A CPU halt also stops execution. Both stops take precedence over
completing a field or line step. Pause cancels an active line step between
bounded execution slices.

When the player [switches views](GUI.md), the application pauses while the
outgoing view still controls the machine. It opens the new view after the pause completes, or immediately
if the machine is already paused. The player starts execution again with Run
in Studio or Resume in Game.

Run, Step Frame and Step Line keep chip clocks, video and interrupts advancing during CPU
STOP. While the CPU waits, the debugger records no instructions. It can stop at a
breakpoint on the following instruction only after the CPU resumes. Step Inst
bypasses the breakpoint at the current instruction. It advances until an
instruction completes, the CPU remains in STOP, the CPU halts, or a
motherboard keyboard reset interrupts the step. A Color Clock step advances
one Color Clock. The Microcode Inspector shows the resulting progress within
the instruction.
Explicit steps ignore guest input and produce no host sound.

The host runtime applies the GUI's selected speed and paces execution against
wall-clock time. The headless session advances emulated CCKs. A motherboard
keyboard reset ends the current slice and clears field-boundary and instruction
tracking. The application releases held controls and discards queued input from
before the reset. Shortcuts are
listed in the [Debugger Guide](../../../../docs/debugger.md).

## Inspecting code and memory

Game advances the same machine through its ordinary CCK loop. That loop
performs no breakpoint checks, instruction disassembly, trace recording,
historical CPU snapshots, CPU cloning, memory diff capture or debugger
counter updates. On return, the debugger
synchronizes inspection state with the current machine and leaves the
unrecorded interval absent from its history. Both views keep the machine
running during CPU STOP. Manual save/load remains explicit and independent of
history recording.

The register view shows the current CPU state. In the memory viewer, a
developer can jump to an address, read bytes in hex and ASCII, search memory,
and edit bytes. Inspection reads have no guest bus side effects.

Studio's hover help explains displayed CPU registers, status and condition
codes, instruction addresses, microcode phases and staged values, memory
regions, watchpoints and execution or history controls. Use the
[CPU specification](../CPU%20Motorola%20M68000.md), the
[micro-step specification](../CPU%20Micro-Step%20State%20Machine.md) and the
[memory map](../Physical%20Memory.md#installed-storage-and-address-decoding)
to interpret fields and addresses. The Microcode Inspector describes the
emulator's transfer phases. The CPU keeps its request when the bus denies a
transfer, and the other chips continue. For example, when Agnus reserves a Chip
RAM slot for DMA, the CPU retries its Chip RAM access until a slot is available. See
[CPU access through the router](../MemoryBus.md#a-cpu-access-through-the-router)
for other routing and wait cases.

The disassembly listing decodes words at the selected address as M68000
instructions and highlights the current instruction. The developer can browse
surrounding code. The decoder recognizes MOVEP and NBCD and checks whether
effective addresses are legal for the ALU, data, and control-flow forms it
covers. A rejected encoding appears as `DATA.W` and consumes one word,
keeping the listing aligned with the input stream.

The developer can replace an instruction in place by entering assembly that
produces the same number of bytes. Editing the PC, patching an instruction, or
restoring a historical CPU state restarts instruction tracking. On the next
Run, the debugger checks the breakpoint before executing the instruction.

## Stopping at a location

Add a breakpoint from a disassembly row or from the breakpoint panel. The
breakpoint targets a program-counter address and can require a CPU register
condition. Use the panel to enable, disable, or remove it. Developers can
configure and highlight read/write watchpoint ranges in memory. The roadmap
tracks [stopping at a watchpoint](../../../../ROADMAP.md#debugger-execution-control)
as unfinished work.

## Following earlier execution

During explicit instruction, CCK, line and frame steps, the execution trace records
recent instruction addresses, opcodes, disassembly, CPU state and Color Clock
positions. Developers can enable history to record CPU snapshots before those
instructions. They can then browse the recordings in either direction. Selecting
a snapshot restores the CPU state for inspection only. Memory and the rest of
the machine keep their current state. History starts disabled.

During continuous Run, the debugger checks enabled PC breakpoints and their
conditions against the current CPU state without disassembling instructions,
writing trace entries, recording snapshots for history, repeatedly cloning
CPU state or capturing memory diffs. An ordinary pause keeps this policy until
the field boundary. On Stop, existing entries remain available and the
unrecorded interval remains absent from the record.

Game and Studio choose separate bounded slice loops that advance the same
machine Color Clock primitive. Studio borrows the live machine and uses its
running flag, request to pause at a field boundary, partial instruction and
retired-instruction count. A headless session brings this tracking with it when
adopted by the GUI.
Studio reads the retired-instruction total from the machine for each stopped
inspection, including the first inspection after adopting a paused headless
session. When execution stops, the debugger synchronizes its clocks and memory
comparison baselines with the current machine. When returning from Game,
Studio starts collecting diagnostics only after the machine has paused.

## References

- [Headless debugger session](../../../../crates/debugger/src/session.rs)
- [Studio controls, trace and history](../../../../crates/debugger/src/studio.rs)
- [Disassembler source](../../../../crates/disassembler/src/disassembler.rs): M68000 instruction decoding used by the debugger.
- [Developer Studio GUI](GUI.md): Placement of the debugger views in the application.
- [CPU specification](../CPU%20Motorola%20M68000.md): Meaning of the CPU state and instruction execution being inspected.

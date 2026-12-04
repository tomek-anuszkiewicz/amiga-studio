---
title: "Mouse"
aliases: ["Amiga 500 Mouse"]
tags: ["amiga", "design", "mouse", "input", "game_ports"]
category: "Design"
subsystem: "game_ports"
status: "active"
created: 2026-09-04
updated: 2026-12-04
related: ["[Game Ports.md](Game%20Ports.md)"]
tracked_paths:
  - "crates/game_ports/src/mouse.rs"
  - "crates/game_ports"
---

# Mouse

The Amiga 500 mouse connects to a [game port](Game%20Ports.md). As the mouse moves, it generates
two phased signals for each axis. The order of their transitions tells the
Amiga which way the mouse moved. The Amiga counts the pulses in small
position counters that wrap when they reach their limits. Software compares
consecutive counter readings to calculate relative movement. The pulses
report movement alone and carry no absolute screen coordinates.

The mouse model tracks the signal phase and queues host movement separately
for each axis without allocating memory. It adds each incoming movement
delta to the pending total and clamps the result to the signed 32-bit range.
During each Color Clock (CCK), the model consumes one step on each axis
with pending movement. A step changes the level of exactly one of that
axis's two connector signals, following a sequence called Gray code.
[Denise](Denise.md) owns the wrapping counters.

The button switches use separate port lines. The [game-port model](Game%20Ports.md)
routes movement and button signals to the chips that sense them.


## References

- The [Game Ports specification](Game%20Ports.md) describes port ownership and device connections.
- The [mouse source](../../../crates/game_ports/src/mouse.rs) implements the mouse device model.
- The [game ports source](../../../crates/game_ports/src/game_ports.rs) connects the mouse to a game port.
- [Amiga Hardware Reference Manual, Chapter 8](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md) describes mouse quadrature, wrapping counters and buttons.

---
title: "Joystick"
aliases: ["Amiga Joystick"]
tags: ["amiga", "design", "joystick", "input", "game_ports"]
category: "Design"
subsystem: "game_ports"
status: "active"
created: 2026-09-04
updated: 2026-11-16
related: ["[Game Ports.md](Game%20Ports.md)"]
tracked_paths:
  - "crates/game_ports/src/joystick.rs"
  - "crates/game_ports"
---

# Joystick

An Amiga joystick plugs into a [game port](Game%20Ports.md). In the emulator,
the [`game_ports::joystick` module](../../../crates/game_ports/src/joystick.rs)
models the device, and the [`game_ports` crate](../../../crates/game_ports/src/game_ports.rs)
connects it to a port.

Four active-low contacts report which directional switches the player has
closed. A separate line carries the fire button state. The Amiga can read
multiple contacts at once, so it can detect diagonals. Denise exposes
LEFT/RIGHT in JOY bits 9/1. Taking the XOR of the two low bits of each axis
gives FORWARD/BACK, including when the player holds a diagonal. The joystick
supplies the switch signals that the [game ports](Game%20Ports.md) route to
the chips.


## References

- [Game Ports](Game%20Ports.md): Game port ownership and device connection.
- [Joystick source](../../../crates/game_ports/src/joystick.rs): Joystick device model.
- [Game ports source](../../../crates/game_ports/src/game_ports.rs): Joystick connection to a game port.
- [Amiga Hardware Reference Manual, Chapter 8](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md): Explains digital joystick direction and button signals.

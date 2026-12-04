---
title: "Joystick"
aliases: ["Amiga Joystick"]
tags: ["amiga", "design", "joystick", "input", "game_ports"]
category: "Design"
subsystem: "game_ports"
status: "active"
created: 2026-09-04
updated: 2026-12-04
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
closed. A separate line carries the fire button state. The [game ports](Game%20Ports.md)
route these connector levels to the chips. When the player holds a diagonal,
two direction contacts close at once.

Software reads Denise's `JOY0DAT` or `JOY1DAT` register for the corresponding
port and decodes each direction as shown below. A decoded value of 1 means
that the switch is closed, including when two switches close for a diagonal.

| Direction | How to decode it |
| --- | --- |
| Left | Read bit 9. |
| Right | Read bit 1. |
| Forward | Calculate bit 9 XOR bit 8. |
| Back | Calculate bit 1 XOR bit 0. |


## References

- [Game Ports](Game%20Ports.md): Game port ownership and device connection.
- [Joystick source](../../../crates/game_ports/src/joystick.rs): Joystick device model.
- [Game ports source](../../../crates/game_ports/src/game_ports.rs): Joystick connection to a game port.
- [Amiga Hardware Reference Manual, Chapter 8](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md): Explains digital joystick direction and button signals.

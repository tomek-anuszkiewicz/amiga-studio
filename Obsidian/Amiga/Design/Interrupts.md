---
title: "Amiga 500 Interrupt Controller"
aliases: ["Interrupts", "Interrupt Controller", "INTENA", "INTREQ", "IPL", "Paula Interrupts"]
tags: ["amiga", "design", "interrupts", "paula", "cpu"]
category: "Design"
subsystem: "paula"
status: "active"
created: 2026-09-19
updated: 2026-12-04
related: ["[Paula.md](Paula.md)", "[CPU Motorola M68000.md](CPU%20Motorola%20M68000.md)", "[Machine Loop.md](Machine%20Loop.md)"]
tracked_paths:
  - "crates/paula/src/interrupts.rs"
  - "crates/paula/tests/test_interrupts_priority.rs"
---
# Amiga 500 Interrupt Controller

The interrupt controller in [Paula](Paula.md) collects requests from the Amiga's chips
and peripherals. It uses the enable mask to select the highest priority
among the enabled pending requests. On the Amiga, Paula drives the interrupt
priority lines of the [Motorola 68000](CPU%20Motorola%20M68000.md) directly. In the emulator, the
[machine loop](Machine%20Loop.md) delivers the selected level to the CPU.

The internal [`paula::interrupts` module](../../../crates/paula/src/interrupts.rs)
implements the controller. This chapter belongs to the [Paula specification](Paula.md).
The controller's component tests live under `crates/paula/tests/`.

Vertical blank, a completed Blitter or disk transfer, an audio channel event
or a CIA interrupt can set a pending request. If the level delivered by the
[machine loop](Machine%20Loop.md) exceeds the CPU's current mask, the CPU may enter
the corresponding interrupt exception. The request stays pending until guest
software clears it through `INTREQ`.

CIA-A IRQ, Agnus INT3 and CIA-B IRQ reach Paula as captured active-low
INT2/INT3/INT6 input levels. Paula applies due CPU register writes before
sampling the inputs. An asserted input sets its request latch, which stays set
after the input releases. In the emulator, if a guest write to `INTREQ` clears
the request and Paula then samples the corresponding asserted input in the same
CCK, Paula sets the latch again. Silicon measurements of the race are
unavailable here. The motherboard drives IPL in the same phase before the CPU
runs, with no additional CCK delay. The
[machine loop specification](Machine%20Loop.md#connections-advanced-within-the-step) defines the phases, and the
[Paula specification](Paula.md#register-propagation) defines the order of writes and input sampling.

## Register and priority contract

The approved [Paula sync model](Paula.md#rga-synchronization-and-vertb) requests
VERTB on entry into STREQU, once per field in the normal Agnus sequence.
Repeated STREQU and STRLONG do not request it again. A captured sync event sets VERTB after Paula applies due INTREQ writes.
CPU sync selections act immediately.
The request remains pending until software clears it, independently of the
equalization latch. Agnus no longer supplies a decoded VBlank event.

HRM 7 Interrupts and Figure 7-4 define fourteen request sources. The master
bit in INTENA controls delivery. INTREQ retains pending requests. SET/CLR
affects only bits written as one, and reads leave pending requests intact.
The highest enabled source group selects IPL. The groups are TBE/DSKBLK/SOFT
at level 1, PORTS at level 2, COPER/VERTB/BLIT at level 3, audio at level 4,
RBF/DSKSYN at level 5 and EXTER at level 6. Paula has no level-7 source. In
the common bit assignment in Appendix A, the register latches retain bits
0-14, and only bits 0-13 take part in choosing the source. CPU exception
handling leaves those latches intact. Under the existing CCK policy, Paula
applies local audio/UART request pulses and delivered input levels after due
software writes.

## References

- The [Paula specification](Paula.md) describes chip ownership and how interrupts fit into it.
- The [machine loop specification](Machine%20Loop.md) describes delivery of Paula's interrupt level to the CPU.
- [Amiga Hardware Reference Manual, Chapter 7](../Reference/Hardware%20Reference%20Manual/07%20-%20Chapter%207%20-%20System%20Control%20Hardware.md) describes hardware interrupt control and priority levels.

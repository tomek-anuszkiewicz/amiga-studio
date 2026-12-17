---
title: "Platform Quirks & Invariants Catalog"
aliases: ["Platform Quirks Catalog", "Hardware Quirks Index", "Silicon Traps Catalog"]
tags: ["amiga", "design", "quirks", "invariants", "m68000", "chipset"]
category: "Design"
subsystem: "general"
status: "active"
created: 2026-09-12
updated: 2026-12-15
related: ["[General Architecture.md](General%20Architecture.md)", "[CPU Motorola M68000.md](CPU%20Motorola%20M68000.md)", "[CPU Micro-Step State Machine.md](CPU%20Micro-Step%20State%20Machine.md)", "[MemoryBus.md](MemoryBus.md)", "[Physical Memory.md](Physical%20Memory.md)", "[Custom Chip Register Ownership and Access Matrix.md](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md)"]
---

# Platform Quirks & Invariants Catalog

- **Parent Architectural Hub:** [General Architecture.md](General%20Architecture.md)
- **Owning specifications:** [CPU Motorola M68000.md](CPU%20Motorola%20M68000.md) | [CPU Micro-Step State Machine.md](CPU%20Micro-Step%20State%20Machine.md) | [Physical Memory.md](Physical%20Memory.md) | [MemoryBus.md](MemoryBus.md)

This catalog points out behavior that a simpler CPU pipeline or Amiga bus
model could miss. The linked subsystem specifications define the
implementation. The hardware references show where its behavior can be
compared with the physical machine, and the notes identify what those
sources leave open.

---

## 1. Scope

The [SingleStep contract](Verification/CPU%20SingleStepTests.md) describes how CPU verification
checks instruction semantics against SingleStep and the Motorola references.

The [CPU specification](CPU%20Motorola%20M68000.md) describes the external interface. The subsystem
specifications define DMA scheduling, address decoding, and the ROM overlay.
This catalog records ordering and fault effects that an instruction-level
model can miss, the Amiga-specific TAS write exception, refresh sync strobes,
and the limits of fixed open-bus values.

---

## 2. Motorola 68000 Silicon Quirks & CPU Pipeline Traps

| Case | Ordering or fault effect | Detail |
| :--- | :--- | :--- |
| Memory read-modify-write | Prefetch can read the next instruction word before the operand write. Reversing the order changes self-modifying code. | [CPU Micro-Step State Machine.md](CPU%20Micro-Step%20State%20Machine.md) |
| `DBcc` counter expiry | With a false condition and `Dn.w = 0`, the CPU decrements the counter to `$FFFF`, reads the branch target speculatively, then refills from the fallthrough address. The path takes 14 CPU clocks and three reads. | The supplied SingleStep `DBcc.json` covers the 12-clock condition-true path but omits counter expiry. See [Motorola User's Manual, Table 8-9](../Reference/68000%20User's%20Manual/08%20-%20Section%208%20-%2016-Bit%20Instruction%20Execution%20Timing%20%26%20Bus%20Tables.md), the [SingleStep coverage limit](Verification/CPU%20SingleStepTests.md#12-input-scope-and-complete-verification), and the [focused CPU test](../../../crates/cpu/tests/test_cpu_dbcc.rs). |
| Dual-memory address error | A faulting source read in `CMPM` or predecrement `ADDX` enters Vector 3 before the destination address register advances. | [CMPM](../../../crates/cpu/src/instructions/cmpm.rs) and [ADDX](../../../crates/cpu/src/instructions/addx.rs) sequences |
| `(An)+` address error | A faulting word/long read retains the postincrement; a faulting write does not increment the register. | [CPU instruction sequences](../../../crates/cpu/src/instructions) |
| `MOVE` to `-(An)` | Prefetch precedes the store. Long stores write the low word first; a rejected transfer preserves only address updates already reached. | [Long MOVE sequence](../../../crates/cpu/src/instructions/move_l.rs) |

---

## 3. Amiga Bus Exception

| Case | Hardware effect | Detail |
| :--- | :--- | :--- |
| `TAS` on Chip or Slow RAM | The Amiga bus drops the memory write phase; condition codes reflect the read, but the stored byte remains unchanged. Other memory banks use the ordinary write path. | [MemoryBus.md](MemoryBus.md#rtc-and-exceptional-access-paths) |

### CPU writes to refresh sync strobes

`STREQU`, `STRVBL`, `STRHOR`, and `STRLONG` are address strobes that Agnus
normally presents during refresh slots to synchronize Denise. The manual also
lists Paula for `STRHOR`. The [register matrix](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md) records the
documented function of these strobes and the prohibition on Copper writes.

A CPU write through [MachineBus](MemoryBus.md) can select the same offsets, so treating them
as unused storage would discard a possible synchronization effect.

[Hardware Reference Manual, Appendix A](../Reference/Hardware%20Reference%20Manual/09%20-%20Appendix%20A%20-%20Register%20Summary%20%28Alphabetical%29.md#strequ-strhor-strlong-strvbl) establishes the refresh-time strobes.
The response of physical Denise and Paula chips to an extra CPU-initiated
strobe still needs to be observed.

The current router delivers all four addresses to [Denise](../../../crates/denise/src/registers.rs) and [Paula](../../../crates/paula/src/registers.rs).

In the [approved receiver model](Paula.md#rga-synchronization-and-vertb), Paula handles these
addresses through `strobe_sync(address)`. It captures DMAL on the three line
markers, requests VERTB on entry into STREQU, and leaves its state unchanged
on STRLONG. When the CPU selects an address, the strobe takes effect
immediately with no queue entry, even when the data queues are full. The tests
establish these effects in the model. The physical effect and exact edge
timing of an extra CPU strobe remain open.

### Open bus and opposite-direction register access

The router uses fixed open-bus values for unmapped physical memory,
inactive CIA lanes, absent RTC responses, and custom-register addresses
without a modeled read. It returns `$FF` for an undriven byte lane and
`$FFFF` for a word, regardless of which device last drove the data lines.
The value a particular physical bus cycle returns remains open. A read
of `COPJMP1` or `COPJMP2` strobes the Copper in the model and also
returns `$FFFF`.
[Physical memory](Physical%20Memory.md) and [MachineBus](MemoryBus.md)

`BLTDDAT` and `DSKDATR` are early DMA read addresses. Agnus initiates these
transfers to Chip RAM at the scheduled DMA time. A CPU read of either address
does not fetch the blitter result or disk DMA word. The manual explicitly
says that the microprocessor cannot read `BLTDDAT`. The current `MachineBus`
returns the fixed open-bus approximation `$FFFF`. The exact value driven
or retained during a physical CPU read cycle remains open.
[Hardware Reference Manual, Appendix B](../Reference/Hardware%20Reference%20Manual/10%20-%20Appendix%20B%20-%20Register%20Summary%20%28Address%20Order%29.md)
and [Appendix A](../Reference/Hardware%20Reference%20Manual/09%20-%20Appendix%20A%20-%20Register%20Summary%20%28Alphabetical%29.md#bltddat)

The [custom-register ownership matrix](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md) lists
the documented directions for access. [Hardware Reference Manual, Appendix A](../Reference/Hardware%20Reference%20Manual/09%20-%20Appendix%20A%20-%20Register%20Summary%20%28Alphabetical%29.md)
warns that access in the opposite direction can affect the device. Reading a
write-only register can disturb its contents, and writing a read-only register
can produce unexpected results. The manual gives no universal value for unused
register addresses.

The emulator reproduces only explicitly handled side effects. A fixed
`$FFFF` response leaves open whether the corresponding physical read would
disturb the device. The [roadmap's bus fidelity work](../../../ROADMAP.md#deferred-bus-and-peripherals)
defers investigation of exact values and other side effects.

---

### Gary aliases and inactive CIA lanes

The [motherboard decoder](MemoryBus.md#cia-and-boot-overlay) uses independent active-low
A12/A13 selects for CIA banks `$A0-$BF` and also routes both `$DE/$DF` custom
banks. Inactive CIA read lanes and unconnected selector B return fixed `$FF`,
independent of the data word last driven on the motherboard. Byte writes reach
every selected CIA regardless of address parity. These rules describe address
selection. The effects of an accepted transfer and queued register capture
follow separate rules.

[Roadmap 12.1](../../../ROADMAP.md) defers additional model-dependent mirrors, data retention and
decay, and external bus-error behavior.

### Final word of a disk read

When a program asks Paula to read a block, the final two bytes of its
destination buffer can retain their old contents. If no earlier word is
waiting for RAM when Paula assembles the last word, Agnus receives no
request for it and leaves the pointer two bytes short. If an earlier word
is pending and the FIFO has space, both words reach RAM before Paula
signals completion. [Paula](Paula.md#reconstructed-disk-engine-contract)
and [DMA](DMA.md#paula-request-framing-and-state-ownership)

Commodore documents the possible missing word in
[Chapter 8 of the Hardware Reference Manual](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md#disk-dma-channel-control).
A [logic-analyzer capture (steps 14–15)](https://www.techtravels.org/2026/08/from-flux-to-filenames-335ms-inside-paula/) on a PAL A500 with a
Gotek recorded 7,357 consecutive transfers for a request of 7,358, followed
by the block interrupt. The capture locates the loss at the end. Keith
Monahan's [analysis of the 8364R7 circuit (section 6.3)](https://www.techtravels.org/wp-content/uploads/2026/08/Inside_Paulas_Floppy_Controller_Part_I.pdf?v=20260904#page=39)
explains how the final count and the earlier words in the FIFO determine the
outcome.

In the [mounted-drive test](../../../crates/machine_loop/tests/test_floppy_media_dma.rs) with the corrected native
controller, a four-word PAL read of the same ordinary ADF header delivered
three words when the FIFO was empty and four when one word was pending.
The disk pointer advanced six and eight bytes respectively.

### Disk cell timing for synthesized tracks

The Hardware Reference Manual gives nominal two-microsecond FAST cells.
The patent's double-density write mode emits a bit every 14 system clocks
and corrects the adder count to keep that interval. The Technical Reference
Manual specifies two system clocks per chipset color clock, so the modeled
FAST write period is seven CCKs. At the PAL and NTSC clocks that is about
1.974 and 1.956 microseconds, respectively. The modeled slow write period
is fourteen CCKs. Synthesized tracks and recordings share a grid that
counts complete nominal FAST cells and spaces them evenly over a turn. An
untouched raw track uses the same spacing rule with its declared cell count.
The last cell ends at INDEX. The write serializer keeps its own cadence, and
the drive records its pulses at the angles where they arrive. At nominal
300 RPM, boundaries eight synthesized cells apart usually cross 56 CCKs
apart and occasionally 57.
The byte-ready interval also depends on the pulses and Paula's recovered phase.
A 16-microsecond interval is about 56.75 PAL or 57.27 NTSC CCKs.
[Hardware Reference Manual, disk control](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md) · [US4780844A, write mode](https://patents.google.com/patent/US4780844A/en) · [Technical Reference Manual, clocks](../Reference/A500%20A2000%20Technical%20Reference%20Manual/03%20-%20Section%203.1%20Designing%20hardware%20for%20the%20Amiga%20Expansion%20Architecture.md#clocks)

On PAL emulator revision `a05997f`, Paula serialized 2,048 bits in
14,336 CCKs. For the alternating test pattern, DSKBYTR reported bytes
56 or 57 CCKs apart on the former uniform synthesized track and 56 CCKs
apart when reading the recording. A separate input with every eighth
transition interval shortened from 14 to 13 CCKs produced 55- and
56-CCK byte intervals. These observations refer to emulator runs.
Physical readback timing, INDEX phase and recorded splice tolerances
remain unmeasured here.
[Drive cell timing](Floppy.md#autonomous-adf-reads-and-continuation) · [Paula's disk engine](Paula.md#reconstructed-disk-engine-contract)

## 4. Manuals and Other References

- [Motorola 68000 instruction prefetch](../Reference/Instruction%20Prefetch%20on%20the%20Motorola%2068000%20Processor.md): Bus ordering and prefetch context.
- [Motorola 68000 Programmer's Reference Manual](../Reference/68000%20Programmer's%20Reference%20Manual): Documented instruction and exception semantics.
- [Motorola 68000 User's Manual, Table 8-9](../Reference/68000%20User's%20Manual/08%20-%20Section%208%20-%2016-Bit%20Instruction%20Execution%20Timing%20%26%20Bus%20Tables.md): Distinguishes the 10-, 12-, and 14-clock `DBcc` paths and their read counts.
- [SingleStepTests-680x0](../../../ref_src/SingleStepTests-680x0/68000/v1): Software-generated state and bus-cycle vectors; individual cases still require interpretation.
- [Amiga Hardware Reference Manual, Appendix A](../Reference/Hardware%20Reference%20Manual/09%20-%20Appendix%20A%20-%20Register%20Summary%20%28Alphabetical%29.md): Documents the hazards of opposite-direction and unused custom-register accesses.
- [Amiga Hardware Reference Manual, Appendix B](../Reference/Hardware%20Reference%20Manual/10%20-%20Appendix%20B%20-%20Register%20Summary%20%28Address%20Order%29.md): Defines early DMA reads and identifies `BLTDDAT` and `DSKDATR` as dummy addresses.

---
title: "Amiga 500 General System Architecture"
aliases: ["A500 Architecture", "General Architecture", "System Topology"]
tags: ["amiga", "design", "architecture", "crates", "topology"]
category: "Design"
subsystem: "general"
status: "active"
created: 2026-08-31
updated: 2026-12-08
related: ["[GUI.md](Application/GUI.md)", "[Machine Loop.md](Machine%20Loop.md)", "[Game Ports.md](Game%20Ports.md)", "[MemoryBus.md](MemoryBus.md)", "[Physical Memory.md](Physical%20Memory.md)", "[CPU Motorola M68000.md](CPU%20Motorola%20M68000.md)", "[Platform Quirks and Invariants Catalog.md](Platform%20Quirks%20and%20Invariants%20Catalog.md)", "[Agnus.md](Agnus.md)", "[Denise.md](Denise.md)", "[Paula.md](Paula.md)", "[Interrupts.md](Interrupts.md)", "[Cross-Chip Signals and Action Dispatch Catalog.md](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md)", "[Custom Chip Register Ownership and Access Matrix.md](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md)", "[Testing Strategy and Quality Assurance.md](Verification/Testing%20Strategy%20and%20Quality%20Assurance.md)"]
---

# Amiga 500 General System Architecture

> [!NOTE]
> The [physical bus topology](#11-physical-bus-topology--inter-chip-isolation-invariant) defines how chips stay isolated. The [cross-chip signal catalog](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md) defines signal directions and delivery phases.

---

## 1. System Block Diagram & Ownership

The top-level machine struct, A500, owns and coordinates all subsystems.
The diagram shows how the machine connects them without circular handles.

```mermaid
graph TD
    A500["A500 Machine Loop"] --> CPU["CPU (Motorola 68000)"]
    A500 --> BUS["MemoryBus (24-bit / 16-bit)"]
    A500 --> CLK["Master CCK Counter (u64)"]
    A500 --> AGNUS["Agnus (DMA / Copper / Blitter)"]
    A500 --> DENISE["Denise (Video / Bitplanes)"]
    A500 --> PAULA["Paula (Audio / UART / Interrupts)"]
    A500 --> CIAA["CIA-A (Keyboard / Ports / Timer)"]
    A500 --> CIAB["CIA-B (Disk / Timer)"]

    BUS <--> AGNUS
    BUS <--> CPU
```

- The **top-level machine** (A500) can step one CCK, multiple cycles or a full
  video frame. It also controls reset lines. Before the CPU steps in each CCK,
  the machine loop delivers the interrupt priority level (IPL) selected by
  [Paula's interrupt controller](Interrupts.md). Paula selects the highest
  priority among pending, enabled requests (levels 1–6).
- The **machine loop and MemoryBus** carry signals and bus requests between subsystems. Subsystems hold no references or callbacks to one another.
- **Register timing and signal delivery** use separate phases for motherboard
  signals and downstream engine work. [MemoryBus](MemoryBus.md#custom-registers-and-specialized-chips) defines delays derived from
  reference models and the fallback for data writes whose timing remains
  unresolved. It handles accepted reads and address strobes immediately.
  [CIA](CIA.md#runtime-register-capture-and-bus-synchronization) keeps its E-clock boundary. Some physical propagation delays remain
  unestablished under these model policies.

### 1.1 Physical Bus Topology & Inter-Chip Isolation Invariant

Before designing or implementing coordination between chips, DMA, the bus,
interrupts or peripherals, read the specifications for the components involved.
The [Machine Loop](Machine%20Loop.md) defines master CCK sequencing. The
[CPU bus-cycle specification](CPU%20Motorola%20M68000.md) defines the
four-clock, two-CCK transfer. [MemoryBus](MemoryBus.md) describes how
contention for Chip RAM keeps the active CPU micro-step pending. For
interfaces, use the
[register ownership matrix](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md),
[cross-chip signal catalog](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md)
and [platform invariants](Platform%20Quirks%20and%20Invariants%20Catalog.md).
For unresolved hardware questions, see
[how to choose and cite hardware sources](../../../.agents/skills/TA-Hardware-research/references/hardware-sources.md).

On the motherboard, shared address, data and control lines connect the chips.
The machine loop and memory bus model when signals travel along those lines.

```mermaid
flowchart TD
    subgraph AGNUS_BLOCK ["Agnus (Exclusive Bus Master & Address Generator)"]
        AGNUS_DMA["DMA Channel Pointers\n(BPLxPT, SPRxPT, AUDxPT, DSKPT)"]
        RGA_GEN["Register Address Generator\n(RGA8..1 Bus Driver)"]
    end

    subgraph BUSES ["Physical Motherboard Bus Infrastructure"]
        ADDR_BUS["Agnus DMA Address<br/>$000000-$07FFFF"]
        RGA_BUS["Internal RGA Bus (RGA8..1)"]
        DATA_BUS["16-bit Bidirectional Data Bus (D15..0)"]
    end

    subgraph MEM ["Physical Memory"]
        CRAM["Chip RAM (512 KB)"]
    end

    subgraph RECEIVERS ["Specialized Custom Chips (Passive Bus Latchers)"]
        DENISE["Denise\nLatches BPLxDAT, SPRxDAT\n(Zero Direct Memory Reads)"]
        PAULA["Paula\nLatches AUDxDAT, DSKDAT\n(Zero Direct Memory Reads)"]
    end

    AGNUS_DMA -->|Drives Memory Address| ADDR_BUS
    RGA_GEN -->|Drives Register Offset| RGA_BUS
    ADDR_BUS --> CRAM
    CRAM -->|Places Word onto Bus| DATA_BUS
    RGA_BUS -->|Strobe Match| DENISE
    RGA_BUS -->|Strobe Match / DMAL| PAULA
    DATA_BUS -->|Latched by Strobe| DENISE
    DATA_BUS -->|Latched by Strobe| PAULA
```

1. **Keep the chips isolated**
   - Custom chips (`Agnus`, `Denise`, `Paula`, `CIAs`, `CPU`) **must never** hold direct pointers to one another or call one another's mutating methods directly.
   - The machine loop and `MemoryBus` coordinate all inter-chip interactions, including DMA requests, interrupt lines, blanking and strobes. These interactions represent physical copper traces on the motherboard.
2. **Generate DMA addresses in Agnus**
   - Agnus is the **sole bus master and address generator** for all autonomous Chip RAM DMA channels (Bitplanes, Sprites, Audio, Floppy Disk, Copper, and Blitter).
   - The supported 8370 and 8371 models address the lower 512 KB for DMA. The [Agnus specification](Agnus.md) defines the 18-bit OCS word addresses, their shared mask and the rules for the two register halves.
   - Agnus places the memory address on the Chip RAM address bus. At the same time, it asserts the target custom register offset on the internal Register Address (`RGA`) bus.
3. **Receive DMA data in the owning chip's latch**
   - Denise and Paula own their receiving latches. Their implementations must not hold direct Chip RAM views or `PhysicalMemory` references. For [disk DMA](DMA.md), Agnus supplies the address in both directions. Paula supplies or receives the holding-register word.
   - Specialized chips **never initiate autonomous memory reads**. In an assigned DMA slot, the memory system reads a 16-bit word from Chip RAM and places it on the shared data bus. When the receiving chip sees a matching `RGA` strobe, it latches the word into its internal holding register (`BPLxDAT`, `SPRxDAT`, `AUDxDAT`, `DSKDAT`).
4. **Route motherboard signals through `MachineLoop`**
   - After producers finish their work, the top-level `A500Machine` resolves the wired signals. Each recipient owns its incoming inputs and samples them at the explicit [Machine Loop phases](Machine%20Loop.md#connections-advanced-within-the-step).
   - CIA IRQ, Agnus INT3, TOD, connector controls and status, and RGA synchronization all cross that boundary. The receiver detects edges or samples input levels. The motherboard delivers the physical pin signal without substituting a register write.
   - Granted RGA/data words travel through the existing MemoryBus and register queues. The sender holds the output until acceptance. Disk and audio requests travel through DMAL, and the target chip accepts the register data. Chips may neither notify peers directly nor mutate them directly.

---

## 2. Workspace Crate Architecture & Dependencies

The Cargo workspace keeps chip and peripheral crates under `crates/`.
Each contained engine is a Rust module within the crate that owns it.
An engine can have its own design chapter without a separate Cargo package.

Direct dependencies between workspace crates must follow the rules in
[`APPROVED_CRATE_DEPENDENCIES`](../../../tools/verify/check/check_architecture.py).
The permissions distinguish production, test and build dependencies. The
architecture test checks Cargo metadata for each target platform, including
aliases and optional dependencies. Verification requires an explicit rule
for a new crate or dependency. Re-exports count as dependencies. If you remove
an unused dependency, you may also remove its declaration.

The [save-state layer](Application/SaveState.md) uses the [machine loop](Machine%20Loop.md).
It handles JSON and PNG previews, frontends handle file access, and the core
provides pure snapshots and transports signals. Subsystems have no dependency
on the save format. Agnus owns the beam counters. Receivers synchronize
through RGA events without receiving a projection of those counters.

```mermaid
graph TD
    classDef top fill:#0f2537,stroke:#38ef7d,stroke-width:2px,color:#ffffff;
    classDef core fill:#1e3a5f,stroke:#4f9da6,stroke-width:2px,color:#ffffff;
    classDef chip fill:#2d1b4e,stroke:#9d4edd,stroke-width:2px,color:#ffffff;
    classDef subchip fill:#3b1e36,stroke:#f72585,stroke-width:1px,color:#ffffff;
    classDef periph fill:#1b3b22,stroke:#52b788,stroke-width:2px,color:#ffffff;
    classDef tool fill:#3d2c40,stroke:#d16ba5,stroke-width:2px,color:#ffffff;

    subgraph TopLevel["Top-Level Machine Chassis"]
        ML["machine_loop<br/><code>crates/machine_loop</code>"]:::top
    end

    subgraph Frontend["Frontend and Emulator Boundary"]
        GUI["gui<br/><code>crates/gui</code>"]:::tool
        EX["exchange<br/><code>crates/exchange</code>"]:::top
    end

    subgraph MemoryAndCPU["Memory Storage & CPU Core"]
        CFG["config<br/><code>crates/config</code>"]:::core
        PMEM["physical_memory<br/><code>crates/physical_memory</code>"]:::core
        MBUS["memory_bus<br/><code>crates/memory_bus</code>"]:::core
        RTC["rtc<br/><code>crates/rtc</code>"]:::core
        CPU["m68000<br/><code>crates/cpu</code>"]:::core
    end

    subgraph CustomChips["Custom Chip Coordinators & Coprocessors"]
        AGNUS["agnus<br/><code>crates/agnus</code>"]:::chip
        COP["agnus::copper module<br/><code>crates/agnus/src/copper.rs</code>"]:::subchip
        BLT["agnus::blitter module<br/><code>crates/agnus/src/blitter.rs</code>"]:::subchip
        DMA["agnus::dma module<br/><code>crates/agnus/src/dma.rs</code>"]:::subchip

        DENISE["denise<br/><code>crates/denise</code>"]:::chip
        SPR["denise::sprites module<br/><code>crates/denise/src/sprites.rs</code>"]:::subchip
        FB["frame_builder<br/><code>crates/frame_builder</code>"]:::subchip

        PAULA["paula<br/><code>crates/paula</code>"]:::chip
        AUD["paula::audio module<br/><code>crates/paula/src/audio.rs</code>"]:::subchip
        INTR["paula::interrupts module<br/><code>crates/paula/src/interrupts.rs</code>"]:::subchip

        CIA["cia (A & B)<br/><code>crates/cia</code>"]:::chip
    end

    subgraph Peripherals["Peripherals & Input Devices"]
        GP["game_ports<br/><code>crates/game_ports</code>"]:::periph
        MOU["game_ports::mouse module<br/><code>crates/game_ports/src/mouse.rs</code>"]:::subchip
        JOY["game_ports::joystick module<br/><code>crates/game_ports/src/joystick.rs</code>"]:::subchip
        FLP["floppy<br/><code>crates/floppy</code>"]:::periph
        KBD["keyboard<br/><code>crates/keyboard</code>"]:::periph
    end

    subgraph Diagnostics["Diagnostics, Debugger & Save States"]
        DIS["disassembler<br/><code>crates/disassembler</code>"]:::tool
        DBG["debugger<br/><code>crates/debugger</code>"]:::tool
        SAVE["save_state<br/><code>crates/save_state</code>"]:::tool
        TR["cpu_tests<br/><code>crates/cpu_tests</code>"]:::tool
    end

    SAVE --> ML
    DBG --> SAVE

    %% Chassis Ownership & Routing
    ML --> CPU
    ML --> PMEM
    ML --> MBUS
    ML --> AGNUS
    ML --> DENISE
    ML --> PAULA
    ML --> CIA
    ML --> FLP
    ML --> KBD
    ML --> GP
    ML --> RTC

    %% Contained modules and the retained frame_builder crate
    AGNUS --> COP
    AGNUS --> BLT
    AGNUS --> DMA

    DENISE --> SPR
    DENISE --> FB

    PAULA --> AUD
    PAULA --> INTR

    GP --> MOU
    GP --> JOY

    %% Memory & Bus Connections
    PMEM --> CFG
    FLP --> CFG
    PAULA --> CFG
    PMEM --> RTC
    MBUS --> PMEM
    CPU --> PMEM
    CPU --> CFG

    %% Tooling Dependencies
    DBG --> CPU
    DBG --> PMEM
    DBG --> DIS
    GUI --> EX
    EX --> ML
    EX -->|native targets| DBG
    EX --> SAVE
    EX --> KBD
    EX --> CFG
    EX --> CPU
    EX --> PMEM
    EX --> RTC
    TR --> CPU
    TR --> PMEM
    TR --> DIS
```

The diagram shows ownership and selected connections. A node for an
internal module denotes part of its owning crate. For direct dependencies,
see the current Cargo manifests and the architecture check described above.

On native and browser production targets, `exchange` is the GUI's sole
emulator-facing dependency. The GUI creates the command, reply and owner
event, gameplay input and picture queues. It passes the worker ends to
`exchange` with owned startup values. The crate owns the native thread and
the browser Web Worker adapters and keeps the machine owner, core state and
raw transport private. Host integration owns wake and repaint decisions.
[GUI runtime queues](Application/GUI.md#runtime-queues)

Inside `exchange`, the host and the worker both use the shared protocol and
queue endpoints. The shared code contains detached values and transport and
depends on neither side. The startup adapter hands the worker its endpoints
and startup values. Once started, the machine owner handles requests received
through the command queue and sends replies through the worker endpoint.

Cargo limits the GUI's direct dependencies, and Rust visibility limits its
public access through `exchange` to directional endpoints, typed startup,
exchange-owned values and read-only picture handles. Public re-exports,
signatures, nested results and accessors expose no core types or live state.
Pure helpers accept detached inputs, including values from Studio inspection,
and return exchange-owned values. Key translation uses the canonical keyboard
encodings through `exchange`. The worker applies input to the machine.

The browser Player and the native app share the Game execution path. Only
the native `exchange` build depends on `debugger` and supports Studio commands
and inspection. Browser builds exclude Studio and the debugger crate.

### Workspace layout

Keep crates flat under `crates/*`. Each library declares
`src/<crate_directory>.rs` as its Cargo target. Workspace crates and helper
tools use named roots. `lib.rs` is prohibited.

The machine facade exposes peer subsystems side by side to its core consumers.
`exchange` uses it privately on behalf of the GUI. Collaboration alone does
not justify peer-to-peer re-exports. The shared `config` crate provides a
foundation for the workspace.

The `floppy_image` crate owns ordinary and Extended ADF validation and
conversion. It prepares tracks and converts completed recordings to image
bytes through the `floppy` track API. `exchange` uses it for image validation
and write-back. `save_state` uses it to prepare tracks while retaining
ownership of the save document and its source references. Debugger tests use
the same codec to prepare their fixtures. [Floppy subsystem](Floppy.md)

Put each contained engine in a module of its owner. Agnus owns Copper,
Blitter and DMA. Denise owns sprites. Paula owns audio and interrupts.
Game Ports owns mouse and joystick. Use flat source files with subsystem
prefixes. Re-export subsystem namespaces and useful primary types explicitly.
Glob exports are prohibited. Owners still re-export retained child crates,
such as Denise's `frame_builder`.

The [CPU instruction source layout](CPU%20Motorola%20M68000.md#instruction-source-layout)
defines the exact instruction file groupings. Follow the
[internal migration contract](../../../.agents/references/internal-migrations.md)
before changing an interface or generated format.

### Chipset design chapters

[Agnus](Agnus.md) owns the [DMA](DMA.md), [Copper](Copper.md) and
[Blitter](Blitter.md) chapters. [Denise](Denise.md) owns [Sprites](Sprites.md)
and uses the separate [Frame Buffer](Frame%20Buffer.md) component.
[Paula](Paula.md) owns [Audio](Audio.md) and [Interrupts](Interrupts.md).
[Game Ports](Game%20Ports.md) owns [Mouse](Mouse.md) and [Joystick](Joystick.md).
Each chapter retains the hardware contract and references for its part of
the design. Its `tracked_paths` point to files and tests in the owning crate.


---

## 3. External Interfaces & Data Flow

- The frontend supplies Kickstart ROM images as raw bytes. The disk-image
  adapter converts raw disk image bytes to prepared magnetic tracks before
  the emulated drive receives the medium. When the drive reports a magnetic write,
  the adapter converts the observation to image bytes and the host writes the
  bound file.
- **Host I/O** uses separate paths for video, audio and state.
  - The video renderer writes to a dedicated frame buffer.
  - Audio output goes to separate sample ring buffers.
  - [Save states](Application/SaveState.md) serialize machine state to JSON and restore it from JSON. They exclude the live [RTC](RTC.md) and its separately persisted battery offset.

---

## 4. Subsystem Reference Links

The subsystem notes describe the hardware behavior to reconstruct and cite
the Amiga manuals that explain it. The Rust source links point to the
current implementation. Check what the implementation covers before drawing
conclusions about a hardware path described here.

- [CPU Motorola M68000.md](CPU%20Motorola%20M68000.md): External CPU state, bus interface, prefetch, exceptions, interrupts, and startup.
- [CPU Micro-Step State Machine.md](CPU%20Micro-Step%20State%20Machine.md): Internal microsteps, CCK bus phases, waits, and execution state.
- [CPU SingleStepTests.md](Verification/CPU%20SingleStepTests.md): Verification suite against Tom Harte software-generated reference vectors.
- [CPU Instruction Benchmarking.md](Performance/CPU%20Instruction%20Benchmarking.md): CPU performance test workloads, measurement analysis, and compatible-run comparison limits.
- [Machine Loop.md](Machine%20Loop.md): Machine stepping, reset sequence, and interrupt delivery.
- [MemoryBus.md](MemoryBus.md): 2-phase CCK arbitration, address decoding, and DMA contention.
- [Physical Memory.md](Physical%20Memory.md): Installed RAM and ROM banks, boot overlay, open-bus behavior, and CPU memory contention.
- [Agnus.md](Agnus.md): Master beam counters, DMA arbiter, Copper, and 4-channel Blitter.
- [Denise.md](Denise.md): Video pixel serializer, bitplanes, sprites, palette, and collisions.
- [Paula.md](Paula.md): 4-channel DMA audio, floppy disk MFM controller, serial UART, and central interrupt multiplexer.
- [CIA.md](CIA.md): Dual MOS 8520 Complex Interface Adapters (timers, TOD, SDR, parallel & control ports).
- [SaveState.md](Application/SaveState.md): State serialization model.
- [Configuration.md](Configuration.md): Machine configuration, RAM sizes, chipset models, and ROM injection.
- [Debugger.md](Application/Debugger.md): Headless debugger backend, stepping, breakpoints, and disassembler.
- [GUI.md](Application/GUI.md): Frontend role, game and debugger views, intended input and output paths, scaling, and themes.
- [Joystick.md](Joystick.md): Game port digital/analog joysticks, 4-player parallel adapter, and host gamepad mapping.
- [Game Ports.md](Game%20Ports.md): Dual 9-pin controller ports (Port 1 & Port 2), signal routing across Denise, Paula, and CIA-A, and host event routing.
- [Mouse.md](Mouse.md): Amiga 500 mouse connected to a game port.
- [Keyboard.md](Keyboard.md): Independent keyboard controller, CIA-A serial reading, A500 reset, and the power LED's audio-filter connection.
- [Floppy.md](Floppy.md): Drive behavior integrated with disk-related registers and signals from CIA-A, CIA-B, Paula, and Agnus.
- [RTC.md](RTC.md): OKI MSM6242B real-time clock, battery-backed registers, BCD calendar, and 24/12h timing.
- [Platform Quirks and Invariants Catalog.md](Platform%20Quirks%20and%20Invariants%20Catalog.md) collects hardware quirks, timing cases, and invariants for the CPU, chipset, and memory bus.
- [Cross-Chip Signals and Action Dispatch Catalog.md](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md) documents which signals connect the chips, how they propagate, and how the emulator resolves conflicts and dispatches actions.
- [Custom Chip Register Ownership and Access Matrix.md](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md): Column definitions and table format for documenting custom register ownership, access, propagation, and timing.
- [Testing Strategy and Quality Assurance.md](Verification/Testing%20Strategy%20and%20Quality%20Assurance.md): 3-Tier Testing Architecture, external tests/ architecture, and verification tooling.

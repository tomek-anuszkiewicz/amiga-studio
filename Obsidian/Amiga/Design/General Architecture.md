---
title: "Amiga 500 General System Architecture"
aliases: ["A500 Architecture", "General Architecture", "System Topology"]
tags: ["amiga", "design", "architecture", "crates", "topology"]
category: "Design"
subsystem: "general"
status: "active"
created: 2026-08-31
updated: 2026-12-18
related: ["[GUI.md](Application/GUI.md)", "[Machine Loop.md](Machine%20Loop.md)", "[Floppy.md](Floppy.md)", "[SaveState.md](Application/SaveState.md)", "[MemoryBus.md](MemoryBus.md)", "[Cross-Chip Signals and Action Dispatch Catalog.md](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md)", "[Custom Chip Register Ownership and Access Matrix.md](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md)"]
---

# Amiga 500 General System Architecture

When a player selects **Run**, the GUI on the main thread sends a command to
the Exchange worker. The worker owns the live Amiga and uses host time to
schedule short batches of emulation called slices. The machine loop advances
the emulated hardware in Color Clocks (CCKs) and routes signals between
components. Each chip owns its own state. The host handles presentation and
storage outside that clock loop.

```mermaid
flowchart LR
    Host["Host<br/>GUI and platform services"]
    Worker["Exchange worker<br/>Owns the live Amiga"]
    Machine["Machine loop<br/>Steps the board and routes signals"]
    Host -->|Controls, input and media| Worker
    Worker -->|Status, pictures and storage work| Host
    Worker -->|Clock step limit per slice| Machine
```

[Application runtime](#application-runtime) ·
[Motherboard and bus](#11-physical-bus-topology--inter-chip-isolation-invariant) ·
[Workspace layout](#workspace-layout)

## Application runtime

On startup, the GUI creates four typed queues through Exchange, keeps one end
of each, and hands the other ends and owned startup values to a native thread
or browser Web Worker. Both sides use Exchange's shared protocol. Wake
messages tell the recipient to check the queues. The queued values carry the
data.

| Queue | What crosses the boundary |
| --- | --- |
| Commands | The host requests an action such as Run, Pause, mounting a disk or getting the stopped picture. |
| Replies and owner events | The worker returns results by request ID and sends status changes and storage work as they arise. |
| Gameplay input | The host submits ordered input events. Exchange translates host keys using the emulated keyboard's encodings, and the worker applies the input. |
| Pictures | The worker publishes picture information and a read-only handle to the pixels. The host uses it to update the display. |

Native Studio can inspect and process detached copies of the stopped machine
while the worker retains the live state. The native application and browser
Player share the Game execution path. The browser build contains only Player
and excludes the debugger crate. [GUI runtime queues](Application/GUI.md#runtime-queues),
[Studio inspection](Application/GUI.md#native-studio-inspection)

### Run and Pause

The main thread schedules input and screen updates on host time. The worker
uses its own elapsed-time clock to schedule slices. Native can park while
waiting for an event. In the browser the worker yields to its event loop
between slices and resumes on a message or timer. Each Game slice has a
maximum number of CCKs. The machine loop advances one CCK at a time until
it reaches that limit, a video field completes or execution stops. A field
is one raster pass, including either half of an interlaced picture. The limit
gives the worker another chance to service commands even if a field is still
in progress.
[Idle scheduling](Application/GUI.md#fatal-errors-and-idle-scheduling),
[Game slice](../../../crates/machine_loop/src/emulator_loop.rs)

When the player selects **Pause** during Run, the worker handles the command
between slices. It can stop immediately when already at a completed field.
Otherwise it accepts the request and runs to the next completed field. An
acceptance reply can therefore still report a running machine. The GUI
requests the stopped picture after a reply or status event confirms the stop.
The request observes the stopped raster at its current CCK without advancing
the machine. [Stopped pictures](Application/GUI.md#requesting-the-stopped-picture)

Native and browser use the same CCK order. Keep host clocks, GUI work, image
conversion and file access at their application boundaries. Work added inside
the CCK loop runs at hardware step frequency. At field or stop boundaries,
the worker can publish pictures and hand completed disk work to the host.
If all spare picture buffers are occupied during Run, the worker can skip a
publication and continue advancing the machine. Audio samples use separate
ring buffers. [Picture delivery](Application/GUI.md#presenting-a-picture),
[audio output](Application/GUI.md#input-and-output),
[machine clock phases](Machine%20Loop.md#one-color-clock)

### Mount a disk

When a player selects a disk and drive, the worker handles the mount command
between slices. To replace a disk, it ejects the old disk before asking the
host to open the new source. The native host opens and reads the selected file
in a background task. For a packaged browser disk, the page reads the
committed image from IndexedDB. It uses the embedded image only after a
successful lookup finds no record.

The GUI host layer uses `floppy_image` to validate the image and prepare
packed magnetic tracks for the receiving machine's video standard. An
Exchange command carries the tracks, timing and disk identity. If the command
still applies, the worker installs the tracks and replies with the result.
The GUI retains the image bytes and the storage binding for the mount. If the
replacement cannot be opened or validated, the drive stays empty and
write-protected. [Disk image and mount rules](Floppy.md#durable-disk-images),
[host media dispatch](../../../crates/exchange/src/host/disk_dispatch.rs)

### Persist a guest disk write

When guest software writes a disk, the machine loop carries Paula's disk
signals to the emulated drive. The drive changes the magnetic track where
each sample arrives, using the same angular grid for packed cells as
synthesized reads. It stores pulses that fall between cell crossings at
their exact positions. A write closes when the effective write gate goes
inactive, the head changes tracks or the drive loses write eligibility. At
field end or an earlier actual stop, the worker collects each changed track
whose write has ended. The message owns the latest full track, including its
exact pulse positions, and identifies the original mount, disk, drive and
track. Collection proceeds even when the worker skips the picture. An open
write can span multiple fields and stay open while paused. Eject or
replacement discards the outgoing mount's changes and messages still held by
the worker.
[Drive recording](Floppy.md#spindle-heads-and-magnetic-recording),
[worker collection](../../../crates/exchange/src/worker/machine/disks/writes.rs)

The GUI host layer handles recording events independently of picture
delivery and draws. It checks the original mount's authorization and uses
`floppy_image` to apply each complete track to the current disk image in
delivery order for that source. Native storage stages the complete image and
atomically replaces the bound file. Browser storage checks the expected
revision and publishes the image
in one IndexedDB transaction. The completion returns to the worker. A stale
mount cannot change its replacement, and an independent Pause can finish
while storage is pending. Protection changes and normal shutdown wait for
the outstanding work they depend on. [Disk publication and mount access](Floppy.md#durable-disk-images)

### Save and restore

The host supplies Kickstart ROM bytes and handles files or browser storage.
For a save, the machine loop produces a data-only snapshot. The
`save_state` crate serializes the JSON document and encodes the PNG preview.
When restoring durable progress, the GUI opens the current disk images and
prepares tracks for the saved video standard. The worker validates the complete
set before restoring the drive state. The live real-time clock (RTC) and its
independently persisted battery offset stay outside the snapshot. [Save format and restoration](Application/SaveState.md),
[RTC](RTC.md)

## Machine ownership

The machine loop owns the CPU, the motherboard bus, and the peripherals.
The `MachineBus` owns the memory buffers and bank table together with Agnus,
Denise, Paula, the CIAs, and the RTC. The machine loop steps the components,
maintains the master CCK counter and coordinates resets. Each recipient handles
the effects of the signals and register accesses it receives. For example,
Paula selects the highest pending and enabled interrupt priority (levels
1–6), and the machine loop delivers it before the CPU step for that CCK.
[Machine loop](Machine%20Loop.md), [interrupts](Interrupts.md)

### 1.1 Physical Bus Topology & Inter-Chip Isolation Invariant

On the motherboard, the CPU and chips communicate over address, data and
control lines. For autonomous Chip RAM DMA (direct memory access), Agnus
alone assigns bus slots and generates the memory address. In a granted
peripheral transfer, it also selects the destination or source register on
the Register Address (RGA) bus. Chip RAM and the receiving or supplying chip
exchange a 16-bit word on the shared data bus. Denise latches bitplane and
sprite data and Paula latches audio and disk data when their registers are
selected.
For a disk read, Paula supplies the word that goes to RAM. Agnus supplies
the memory address in both directions. The 8370 and 8371 Agnus models use
18-bit word addresses within the lower 512 KB of Chip RAM.
[Agnus address generation](Agnus.md), [DMA transfers](DMA.md),
[Agnus pins and buses](../Reference/A500%20A2000%20Technical%20Reference%20Manual/11%20-%20Section%206%20-%20Fat%20Agnus%20Chip.md)

In the emulator, the machine loop and `MachineBus` model those connections.
CPU, Agnus, Denise, Paula and both CIAs must communicate through those
coordinators. They must never hold a direct reference or callback to another
chip or call a peer's mutating methods. Denise and Paula own their data
latches and have no direct view of Chip RAM or reference to `MemoryState`.
Paula encodes disk and audio requests on the DMAL line, and Agnus samples
them to decide when to grant the transfer. Agnus owns the beam counters.
Denise and Paula synchronize on delivered RGA strobes and keep their own
timing state. [DMA ownership](DMA.md),
[RGA synchronization](Machine%20Loop.md#rga-synchronization-transport)

The machine loop captures outputs such as CIA interrupt requests, Agnus's
Blitter-finished signal and floppy connector levels after the producers step.
Each recipient samples those inputs in its next CCK phase and detects its
own edges. The route delivers the pin level or strobe so the receiving chip
can decide its effect. For queued RGA/data transfers the source retains the
word until all required recipients accept it. `MachineBus` routes register
accesses, handling accepted reads and address strobes immediately and
delivering data writes at the selected delay. CIA accesses follow their own
E-clock boundary. Those phases specify the emulator's delivery order.
Register delays draw on reference models, with fallback timing where the
physical delay remains unknown. [Connector and bus-word delivery](Machine%20Loop.md#captured-connector-transport-and-pending-bus-words),
[custom-register timing](MemoryBus.md#custom-registers-and-specialized-chips),
[CIA sampling](CIA.md#runtime-register-capture-and-bus-synchronization)

On a floppy track, a raw MFM cell spans an angle of rotation. The
motherboard's CCKs advance independently of the spindle. The emulated drive
emits a read pulse on the first CCK when the spindle brings a magnetic
transition to or past the head. The machine loop routes the pulse to Paula's
`DKRD` input on the next CCK. Even equally spaced transitions can fall different
numbers of CCKs apart
when their angular spacing takes a fractional number of CCKs to traverse.
Paula recovers the raw bits from the pulse timing, including zeros in cells
without a pulse, and sets the byte-ready flag in `DSKBYTR` after assembling
eight raw bits. [Drive motion and track cells](Floppy.md#spindle-heads-and-magnetic-recording),
[Paula disk engine](Paula.md#reconstructed-disk-engine-contract),
[disk timing evidence](Platform%20Quirks%20and%20Invariants%20Catalog.md#disk-cell-timing-for-synthesized-tracks)

An ordinary 68000 byte or word access takes four CPU clocks, or two CCKs.
When DMA owns the needed Chip RAM slot, the active CPU bus phase waits.
Consult the signal catalog for delivery phases and their exceptions and the
register matrix for access and ownership before changing a route.
[CPU bus interface](CPU%20Motorola%20M68000.md),
[MachineBus arbitration](MemoryBus.md),
[cross-chip signals](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md),
[custom-register matrix](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md)

## Workspace boundaries

`exchange` is the GUI's sole emulator-facing Cargo dependency. Rust
visibility keeps the raw transport and machine facade private to Exchange.
Public re-exports, signatures, nested results and accessors expose the
detached interface used by the GUI. The machine facade presents peer
subsystems side by side to core consumers. Subsystems own their data-only
state independently of the save format. The save-state crate depends on
the machine loop to capture and restore that state.

The workspace manifest lists the packages. Package manifests give their
dependencies. The architecture checker applies the rules in
`APPROVED_CRATE_DEPENDENCIES` to Cargo metadata for direct workspace
dependencies. Those rules cover production, test and
build dependencies, including optional and renamed dependencies and
target-specific declarations. Re-exports count as dependencies. Adding a
crate or dependency needs an explicit rule, and a declaration can be removed
with the unused dependency it allowed. [Workspace manifest](../../../Cargo.toml),
[architecture dependency rules](../../../tools/verify/check/check_architecture.py)

### Workspace layout

Workspace crates are flat under `crates/*`. Libraries declare named roots
at `src/<crate_directory>.rs`, and helper tools use named roots.
Generic `lib.rs` files are prohibited. Keep contained hardware engines in
their owner's crate and use flat source files with subsystem prefixes.
Export subsystem namespaces and primary types explicitly, including retained
child crates such as Denise's `frame_builder`. Glob exports are prohibited.
Keep peer subsystem exports together in the machine facade. An engine can
have its own chapter even when its source is a module of the owner.

| Responsibility | Where to start |
| --- | --- |
| Host interface and worker | `crates/gui` and `crates/exchange` |
| Board clock, bus, storage and configuration | `crates/machine_loop`, `crates/memory_bus` and `crates/config` |
| CPU and custom chips | `crates/cpu`, `crates/agnus`, `crates/denise`, `crates/frame_builder`, `crates/paula` and `crates/cia` |
| Peripherals | `crates/floppy`, `crates/game_ports`, `crates/keyboard` and `crates/rtc` |
| Disk images and save documents | `crates/floppy_image` and `crates/save_state` |
| Diagnostics and CPU vectors | `crates/debugger`, `crates/disassembler` and `crates/cpu_tests` |

Agnus owns the Copper, Blitter and DMA engines. Denise owns sprites and
uses the separate frame buffer crate. Paula owns audio and interrupts. The
game ports connect player controls to Denise, Paula and CIA-A. Their crate
owns the mouse and joystick modules. The subsystem notes link to the
chapters, source and tests that carry each hardware contract.
[Agnus](Agnus.md), [Denise](Denise.md), [frame buffer](Frame%20Buffer.md),
[Paula](Paula.md), [game ports](Game%20Ports.md)

The `floppy_image` crate validates ordinary and Extended ADFs and converts
between image bytes and magnetic data in memory. The GUI is its sole
production workspace caller. The codec uses `config` for the video standard.
Its integration tests use `machine_loop` for access to the emulated drive.
The Floppy FPS Engine examples in `machine_loop` use the codec as a
development dependency. Exchange carries prepared media and completed
recordings through its protocol. The worker keeps the live drive and mounted
surfaces private. [Floppy image formats](Floppy.md)

Follow the CPU specification for instruction file groupings and the internal
migration rules when changing an interface or generated format.
[CPU source layout](CPU%20Motorola%20M68000.md#instruction-source-layout),
[internal migrations](../../../.agents/references/internal-migrations.md)

## References

- The platform catalog collects hardware invariants and cases that cut across
  the CPU, chipset and bus. The linked specifications distinguish confirmed
  hardware behavior from model behavior and provisional timing.
  [Platform quirks and invariants](Platform%20Quirks%20and%20Invariants%20Catalog.md),
  [hardware source selection](../../../.agents/skills/TA-Hardware-research/references/hardware-sources.md)
- The machine configuration selects installed memory and hardware models.
  The memory specification defines the address map, boot overlay and open bus.
  [Configuration](Configuration.md), [physical memory](Physical%20Memory.md)
- Peripheral specifications trace the connectors and the chips that sample
  them. [CIA](CIA.md), [keyboard](Keyboard.md), [game ports](Game%20Ports.md),
  [floppy](Floppy.md)
- The debugger specification covers Studio's stepping and inspection. The
  verification notes explain what reference comparisons and performance
  measurements can establish. [Debugger](Application/Debugger.md),
  [verification strategy](Verification/Testing%20Strategy%20and%20Quality%20Assurance.md),
  [CPU vectors](Verification/CPU%20SingleStepTests.md),
  [CPU benchmarks](Performance/CPU%20Instruction%20Benchmarking.md)

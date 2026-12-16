---
title: "Machine Loop"
aliases: ["A500 Machine Loop", "Main Machine Loop", "machine_loop"]
tags: ["amiga", "design", "machine-loop", "coordination"]
category: "Design"
subsystem: "machine_loop"
status: "active"
created: 2026-08-31
updated: 2026-12-16
related: ["[General Architecture.md](General%20Architecture.md)", "[MemoryBus.md](MemoryBus.md)", "[DMA.md](DMA.md)", "[Cross-Chip Signals and Action Dispatch Catalog.md](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md)", "[RTC.md](RTC.md)", "[Debugger.md](Application/Debugger.md)"]
tracked_paths:
  - "crates/machine_loop"
---
# Machine Loop

The [machine loop, `A500Machine`](../../../crates/machine_loop/src/machine_loop.rs),
advances the emulated Amiga 500 one Color Clock (CCK) at a time. It determines
when to sample and deliver bus data, interrupt requests, reset signals,
peripheral pin levels and other modeled signals. It routes signals between
components without direct calls between them. Each component handles the
effects locally.

The machine owns the CPU, physical memory, Agnus, Denise, Paula, both CIAs,
the RTC, floppy controller, keyboard, and game ports. Its `cck` field counts
executed Color Clock steps. It creates a temporary router over the owned
components for CPU accesses and Copper custom-register writes. That router
is [`MemoryBus`](MemoryBus.md).

[Agnus](Agnus.md) determines Chip RAM contention and DMA activity. The
[DMA specification](DMA.md) defines its slot schedule and arbitration.

## One Color Clock

`A500Machine::step_cck()` runs the following operations in order.

1. Keep the previously captured `keyboard_reset_asserted` value locally.
   Increment the wrapping master `cck` counter, then advance the non-CPU
   subsystems.
2. If the delivered motherboard keyboard reset input is asserted, perform a
   warm reset and return `false` without stepping the CPU in that call.
3. Otherwise, record the CPU's current `RESET` output, create a `MemoryBus`
   over the machine components, and advance the CPU by one CCK phase.
4. If the CPU newly asserted `RESET` during that phase, reset the external devices
   while preserving the CPU's registers and program counter.

In ordinary builds, the board borrows Chip RAM through a check for the
duration of the Agnus step and the subsequent Paula disk-to-RAM store.
Agnus selects the current slot before issuing a transfer and tells the check
whether the slot grants a DMA word. The store uses the same check, then
the board releases the borrow and publishes contention before stepping the
CPU. An explicit Final build uses direct DMA word access at the same point
in the board step.
[DMA access admission](Physical%20Memory.md#runtime-access-admission)

The return value says whether the CPU completed an instruction during the
step. The non-CPU components continue to advance while the CPU is waiting
or stopped, subject to the keyboard reset path above.

The core stepping helpers all call `step_cck()`.

- `step_cycles` advances the requested number of CCKs.
- `step_instruction` returns after a CCK if the CPU finished an instruction
  during that clock, or if the CPU is stopped or halted.
- `step_line` returns when Agnus's vertical position differs from its value
  at entry.
- `step_frame` returns when that position reaches zero. If it starts at zero,
  the helper first waits for a nonzero position.

A committed guest write to `VPOSW` or `VHPOSW` can change the vertical position
and satisfy the core line or frame condition. The [Developer Studio controls](Application/Debugger.md#controlling-execution)
check natural Agnus raster-line rollover for Step Line and Denise's completed
video field for Step Frame.

## Connections advanced within the step

After the producers finish CCK n, the coordinator captures and routes their
outputs. Recipients sample those values before their steps in n+1. This
applies to CIA IRQ to Paula INT2/INT6, Agnus's Blitter-finished signal to INT3,
synchronization clock edges to CIA TOD, drive control and status, keyboard
reset, and the previously captured disk, DMAL, and RGA paths. Once the
coordinator has routed a value, later changes at the source leave it intact.
Transport continues while the CPU is stopped or waiting. Each chip owns its
sampled levels and edge history.

The coordinator samples independent game-port direction and quadrature,
FIRE, and digital POT button levels directly during the current CCK input
phase. Their timestamps already represent arrival at the receiver pins.
They use no extra copy for a later CCK or wire-delay stage. The receiving chip
still handles decoding and protocol timing.

Paula applies due register writes, then samples its delivered active-low
interrupt inputs. If a CPU clear of INTREQ commits in the same CCK that
Paula samples an asserted input, the input reasserts INTREQ. Sampling a
released input leaves the request latch intact. Transport now supplies
the delay that the synthetic interrupt-register event used to provide.
That event and its reserved queue slot have been removed, and sampling
uses no additional one-CCK input queue. This order defines the CCK model.
Silicon timing for the race remains uncalibrated.

The CIA advances its time-of-day counter (TOD) when it receives a rising edge.
The machine loop delivers the signal and the CIA updates its own counter.
The beam engine marks the edges on the relevant Color Clocks. Synchronization
goes low at the final CCK of a line or frame and returns high at the boundary. The same boundary
events still drive the counter, with the wire level and edge history now
represented explicitly. The marker widths describe digital events and omit
the analog video sync waveform. Full source timing and receiver synchronization
remain reconstruction work.

The [Fat Agnus pin description](../Reference/A500%20A2000%20Technical%20Reference%20Manual/11%20-%20Section%206%20-%20Fat%20Agnus%20Chip.md)
defines INT3* as the output that signals the Blitter has finished.

The [vAmiga slow Blitter](../../../ref_src/vAmiga/Core/Components/Agnus/Blitter/SlowBlitter.cpp)
schedules its BLIT request one DMA cycle later. That scheduling supports an
explicit boundary in the model. The original board's wire delay remains
unmeasured.

The [reconstructed Paula](../../../ref_src/amiga_replacement_project/paula/Paula.v)
samples external interrupt inputs on its own clock phases. The delay from an
input change to sampling still needs to be measured on the original Paula.

The drive latches MTR when SEL activates, so [HRM Table 8-5](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md#table-8-5-disk-subsystem)
requires motor data before select. Tests therefore set MTR in a separate earlier
write and distinguish CIA commitment from connector reception. The one-CCK
sampling boundary defines the order in this model. The manuals give no
such constant for both wires.

Each connection follows its specified delivery phase.

| Connection | Model delivery phase |
| --- | --- |
| Receiver-owned incoming inputs | Before receiver steps in the next CCK |
| Independent game-port digital inputs | At the current CCK input phase, before engine work |
| CIA-A PA0 to Gary OVL | After committed CIA output, before CPU bus access in that CCK |
| CIA-A PA1 to LED/filter indication | Derived on demand from committed PRA/DDRA; no cached board state |
| Paula IPL to CPU | After chip receiver work, before the CPU step in that CCK |
| CPU RESET output | Assertion edge after its CPU phase; reset peripherals once |

The machine stores one `keyboard_reset_asserted` boolean for delivery in
the next CCK. `step_cck()` retains it locally before subsystem work captures
the next source level. If the retained input is asserted, the machine performs
a warm reset before CPU execution. This one-CCK connection uses no second sampled
field or delay queue. The CPU alone holds the delivered IPL input.

Reset cancels pending inputs. Loading a snapshot leaves input sampling and
edge detection to the next modeled step. Paula derives VERTB locally from
the captured RGA sync address, without a decoded vertical-blank event or a
separate VERTB motherboard pin.

The former decoded disk status and request bridges and audio restart bridge
have been removed. Paula encodes requests on DMAL, Agnus owns grants and
addresses, and the common bus delivers audio and disk write words. For disk
reads, the coordinator completes a granted DSKDATR word from Paula into RAM
before advancing the disk pointer.

## Captured connector transport and pending bus words

After all producers finish CCK n, the coordinator resolves the wiring from
source outputs and stores the incoming values in the recipients. At the start
of n+1, it asks each recipient to sample its input before any engine advances.
Incoming values are separate from current levels and edge history. A change
at the source after routing therefore leaves the value waiting to be sampled intact.
Recipients hold these values individually, without a shared PendingPins frame
or per-frame countdown. [`signals.rs`](../../../crates/machine_loop/src/signals.rs)

Independent game-port levels bypass this retention. Once pending inputs and
connector drive levels arrive, the coordinator reads the current devices and
drives CIA-A FIRE, Denise direction and quadrature, and Paula digital POT
inputs. CIA-A holds the delivered PA2–PA5 levels until the next drive-status
change arrives. A byte captured at the end of one CCK arrives at the start of
the next, before the coordinator applies that clock's FIRE levels. Legacy decoded
POT counters still use their next-CCK bridge. Direct button sampling leaves
conversion timing and CIA/Paula output delivery on their existing schedule.

The coordinator owns the pending keyboard reset and determines when OVL
takes effect. The model can derive LED brightness and filter enable from CIA-A
PRA/DDRA on demand, without cached machine fields. The chips own interrupt
and TOD input history, disk inputs, game-port drive inputs, and RGA events.
The model still carries decoded POT counters through an explicit bridge
that adds no electrical pins.

The model has no parallel connector or attached parallel device. CIA-A PB
inputs and FLAG and CIA-B external parallel status inputs use released
levels. The motherboard still connects CIA-B PA0/SP and PA1/CNT. Committed
Port A and enabled serial drivers together determine each shared line
level. A driven low reaches both inputs in the next CCK. CIA port registers
and output drivers remain available.

```mermaid
sequenceDiagram
    participant Source as Source output
    participant Board as Machine Loop
    participant Input as Receiver-owned inputs
    participant Engine as Receiver engine
    Source->>Board: Output exposed during CCK n
    Board->>Input: End of n: store incoming levels or RGA event
    Note over Input: Sampled levels retain their previous values
    Board->>Input: Start of n+1: sample incoming state
    Input->>Engine: Apply levels and detect local edges
```

The transport phase specifies when a recipient samples a value within the CCK
model. The receiver engine has its own latency. Wire delay measurements and
FPGA synchronization fall outside what this phase represents. Captured events must hold through routing, and independent
game-port levels must hold through the input phase. Sub-CCK transitions
are below this resolution. CIA-B FLAG detects an INDEX falling edge once.
Acknowledging ICR while INDEX remains low does not trigger another event.

The serial connector is unconnected and has no serial pin state or
transport. Paula retains idle-high RXD in SERDATR, and CIA-B receives
inactive CTS/DSR/CD. UART registers and CIA-B port logic remain available.
The keyboard, CIA, UART, and quadrature engines handle their inputs locally.
[Native disk verification](../../../ROADMAP.md#native-disk-verification) checks
selected interactions visible to guest software.

Attached serial and parallel devices, connector transport and full
communication verification remain in
[roadmap section 12.4](../../../ROADMAP.md#serial-parallel-device-support).

The Copper, bitplane, and audio/sprite RGA outputs stay at their sources
until every required receiver accepts the delivery by inserting its queue
entry. Inserting all required entries acknowledges the source. Each recipient
then commits its entry after its existing register delay, with no additional
delay for input delivery. If any required slot is unavailable, the owner
stops immediately. The failed delivery leaves the source and every recipient
unchanged. Work already done in that CCK stands, and the failure stops
subsequent CCK work and publication of a completed field.

The [motherboard router](MemoryBus.md) uses the same path to deliver CPU and
Copper writes to their recipients and protects live reads on retry. When a DMA
producer has yet to be reconstructed, tests supply distinct granted words to
check which recipients receive them. Checking when the producer schedules
those transfers requires different tests.

Snapshots preserve each receiver's incoming inputs, sampled levels,
edge history, and queues. They also preserve board reset state and
unaccepted bus outputs. Loading restores those values without polling,
consuming, delivering, or recapturing them. The next CCK resumes from the
saved boundary. Reset cancels in-flight deliveries and initializes released
inputs before sampling resumes.

Current JSON snapshots must provide every pin field. Construction and
reset initialize released levels. The decoder has no compatibility fallback
for missing fields. The snapshot stores no host handles.

The physical controls reach the drives on their scheduled CCK. The floppy
controller retains each drive's activity. The machine owner collects it at a
receiver field boundary or when execution stops so the [GUI](Application/GUI.md)
can show it.

The live machine owns Run, a request to pause at a field boundary, the partial
instruction and the saturating count of retired instructions. A slice accounts for the
retirements reported by the board clock and returns the number retired
during that call. On reset or successful load, session commands clear partial
instruction tracking and cancel requests to pause. Cold reset clears the total. Warm reset and
load retain the receiving session's count. The four fields stay outside
snapshots. Guest and keyboard resets follow their board clock behavior.

## RGA synchronization transport

Agnus keeps beam position in its `hpos`/`vpos` counters and field and line
state. In the first refresh slot it exposes an RGA strobe address, and a
long-line marker can occupy the second slot. The motherboard captures the
event after producers step and delivers it before the next receiver step,
at the existing provisional CCK phase.

Both Denise and Paula receive all four sync addresses. The
[approved Paula model](Paula.md#rga-synchronization-and-vertb) extends the
manual's explicit STRHOR recipient listing. STRLONG
leaves Paula's line phase unchanged. The addresses trigger events. The
receivers get no position structure, persistent sync register values, or
dedicated horizontal-sync wire.

Each receiver owns its synchronization state. [Denise tracks its display
phase](Denise.md#delivered-timing-and-controller-inputs). Paula tracks the horizontal phase and equalization entry for DMAL
and VERTB. The strobe sequence drives those state changes. Instantaneous
beam coordinates would omit that sequence, and the model has no second
automatic beam-counter projection. Exact silicon edge calibration remains
open.

CPU writes use the receiving chip's strobe interface. At accepted selection
they apply the same synchronization operations without a register queue
entry. Snapshots preserve the source output, captured event, recipient
inputs, and local synchronization state.

## Lifecycle around the loop

Construction creates the components from `A500Config` and resets the CPU
against physical memory. It captures released connector levels for the first
delivery and initializes the CPU interrupt level from Paula.

A cold `reset()` resets physical memory, the master counter, chips, and
devices before resetting the CPU. `reset_warm()` uses the physical-memory
warm-reset path to preserve RAM, restores the low-memory overlay, and
restarts the CPU and devices. The CPU asserts its reset output when it
executes a `RESET` instruction. After the CPU phase, the machine calls
`reset_external_devices()` once when it detects a new assertion. That
restores the Kickstart overlay and resets external chips and devices
while preserving RAM and CPU execution state.
[`machine_loop.rs`](../../../crates/machine_loop/src/machine_loop.rs)

On all three reset paths, the [floppy subsystem](Floppy.md#autonomous-adf-reads-and-continuation)
stops drive motors while retaining mounted disks, write protection, the
current head cylinder and the spindle angle. All three paths also keep the
live [RTC](RTC.md), which uses host UTC independently of CCK stepping.

The machine owns the snapshots it creates with `save_state()`. The snapshot
holds the master CCK, configuration, CPU, memory, chips, and peripherals as
pure values, except for the live RTC. `load_state()` restores those values,
including serialized pin levels and unconsumed output changes. The saved
events stay pending until routing resumes on the next modeled CCK.
Loading neither consumes pending events nor creates duplicates. The
restored configuration determines whether [RTC hardware](RTC.md) is present.
RTC time, battery offset, calendar latches and controls remain independent.

The [`save_state` crate](Application/SaveState.md) validates save files, converts
save data to and from JSON and encodes PNG previews. Frontends read and write
the files.

The [Denise](Denise.md) and [frame buffer](Frame%20Buffer.md) specifications
explain how the emulator produces video buffers.

## References

- [`machine_loop.rs`](../../../crates/machine_loop/src/machine_loop.rs): Source of component ownership, CCK ordering, signal dispatch, resets, and stepping APIs described here.
- [`state.rs`](../../../crates/machine_loop/src/state.rs): Defines the machine snapshot and captures and installs its component state.
- [Save document and restore](../../../crates/save_state/src/document/) owns the file envelope, preview encoding and reconstruction of saved and in-memory progress.
- [`signals.rs`](../../../crates/machine_loop/src/signals.rs) and [transport tests](../../../crates/machine_loop/tests/test_signal_transport.rs): Fixed capture/delivery phases, connector direction and serialized continuation checks using deterministic endpoints.
- [General Architecture.md](General%20Architecture.md): Places the coordinator within the machine's component structure.
- [MemoryBus.md](MemoryBus.md): Describes address routing and bus access between the CPU and connected devices.
- [DMA.md](DMA.md): Owns the Agnus transfer schedule and Chip RAM arbitration details.
- [Cross-Chip Signals and Action Dispatch Catalog.md](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md): Records the wider set of modeled inter-chip connections.

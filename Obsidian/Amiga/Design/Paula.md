---
title: "Paula"
aliases: ["MOS 8364"]
tags: ["amiga", "design", "paula", "audio", "interrupts"]
category: "Design"
subsystem: "paula"
status: "active"
created: 2026-09-06
updated: 2026-12-15
related: ["[Audio.md](Audio.md)", "[Interrupts.md](Interrupts.md)", "[Floppy.md](Floppy.md)", "[Game Ports.md](Game%20Ports.md)", "[Agnus.md](Agnus.md)", "[DMA.md](DMA.md)", "[Machine Loop.md](Machine%20Loop.md)"]
tracked_paths:
  - "crates/paula"
---
# Paula

Paula handles four-channel sound, system interrupts, serial communication,
disk data and control, and the proportional inputs of the game ports. Audio
and disk data reach Paula through the machine's custom-chip bus. Paula encodes
requests for that data on DMAL, and [Agnus](Agnus.md) controls the corresponding
DMA transfers and owns their memory addresses.

The [audio](Audio.md) and [interrupt](Interrupts.md) chapters specify their
respective circuits. The [floppy](Floppy.md) chapter explains the drive-side
stream, and the [game ports](Game%20Ports.md) chapter specifies controller
connections.

## Register propagation

Paula's [register setters](../../../crates/paula/src/registers.rs) queue writes
for interrupt, DMA, audio, disk, serial and port registers. Each write takes effect when Paula applies its
queue entry. Direct application is private to Paula. DMACON retains its
**2 CCK** reference-model delay. Other data writes use **1 CCK**. All use
`Pipeline` mode. Paula applies a sync address strobe immediately when the
bus router accepts the selection, bypassing the queue. The strobe's effects
are described below.

[Agnus](Agnus.md) alone owns the audio pointer registers. Paula's audio children retain
their existing engine state. Autonomous audio transitions and disk counters
keep their separate engine interfaces.

Paula queues CPU writes to INTREQ. During its step, Paula applies due
writes and then samples the delivered INT2/INT3/INT6 levels. If a write
clears a request in the same step that Paula samples the corresponding
asserted input, that input sets the request again. Sampling a released
input leaves the request latch as it is. The 32-entry queue holds only
register writes. Paula samples inputs regardless of queue capacity. The
design has no synthetic interrupt selector or reserved input slot.

Attempting to insert an entry beyond capacity stops the owner without early
application or retry. Paula applies and returns every due register write. The [motherboard router](MemoryBus.md#custom-registers-and-specialized-chips)
defines modes, provisional timing and acceptance.

The [register matrix](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md#state-owners-and-hardware-meaning)
identifies the register families, the parts of Paula that own them, and the
methods for accessing them.

A live `read_dskbytr` acknowledges byte availability. Inspection through
`peek_dskbytr` leaves state unchanged, and reading interrupt registers
leaves requests pending.

## RGA synchronization and VERTB

The approved model delivers STREQU, STRVBL, STRHOR, and STRLONG to Paula
through the shared RGA path. [HRM Appendix A](../Reference/Hardware%20Reference%20Manual/09%20-%20Appendix%20A%20-%20Register%20Summary%20%28Alphabetical%29.md#strequ-strhor-strlong-strvbl)
explicitly lists Paula for STRHOR. The additional decoding and VERTB edge follow
the [replacement Paula model](../../../ref_src/amiga_replacement_project/paula/Paula.v).
Original-chip timing remains unmeasured by these sources.

STREQU, STRVBL, and STRHOR reset Paula's horizontal phase and capture the
pending audio and disk request frame, including during vertical blanking.
STRLONG leaves the equalization state alone and does not restart the frame.
When STREQU arrives with the equalization latch clear, Paula sets the
latch and requests VERTB once. Further STREQU events leave the latch set.
STRVBL or STRHOR clears it so a later entry can request VERTB again. In
the normal Agnus sequence this yields one request per field, including
interlaced fields. A CPU write that selects a sync address uses
the same decoder immediately through `strobe_sync(address)`, regardless of
data-queue capacity.

The [machine loop](Machine%20Loop.md#rga-synchronization-transport) delivers a
captured Agnus strobe address before Paula steps. Paula updates its line state before audio and DMAL work and applies
the VERTB request after due register writes. Under this CCK model, a new
request therefore wins a coincident INTREQ clear. Paula derives the VERTB
request from the address. The model has no decoded Agnus VBlank event or
additional VERTB wire.

Snapshots preserve pending RGA delivery, the local phase, the captured
request frame, and the equalization latch. Reset clears them. Restoration
resumes from the saved state without replaying an edge.

## UART reconstruction contract

[HRM Chapter 8, Serial Interface](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md#serial-interface)
and Appendix A define a transmit holding word and a separate shift register.
When the shifter is empty, a nonzero SERDAT moves from the holding word to
the shifter. Transmission sends the start bit
first, then sends data least-significant-bit first through the highest
set bit, which is the stop bit. Each bit lasts SERPER[14:0]+1 CCK. Zero
produces no packet. TBE becomes true and requests its interrupt when the
holding word moves. TSRE becomes true after the final bit time. A second
word can wait in the holding register while the first shifts.

UARTBRK forces the exposed TXD low and leaves CIA RTS/DTR unchanged. The
transmitted word determines TX length. SERPER bit 15 selects eight or nine
received data bits.

Paula's RX input samples the start, data, and stop levels at bit centers.
When a word completes, Paula stores its data and the sampled stop bit in
SERDATR and requests RBF. If another word completes while RBF is still
pending, Paula replaces the data and sets overrun. Acknowledging INTREQ
clears overrun. Reading the data leaves the state as it was.

The motherboard leaves the serial connector disconnected and provides no
serial pin state or transport. Paula shifts outgoing words without automatic
RTS/DTR gating. It receives idle-high RXD, which SERDATR bit 11 reports.
CIA-B receives inactive CTS/DSR/CD. Its PA6/PA7 still provide register and
direction logic for RTS/DTR.

The [UART component tests](../../../crates/paula/tests/test_serial.rs)
check transmit framing and feed deterministic RXD levels to `SerialPort`
to check receive framing. Checking a full exchange requires an attached
device. [Roadmap section 12.4](../../../ROADMAP.md#serial-parallel-device-support)
covers the attached device, connector routing, and full exchange tests.

Snapshots preserve the counter, shifter, and holding state so execution
can continue. The implementation quantizes half-bit sampling to CCK
boundaries. Analog timing remains uncalibrated.

## Pin transport and deferred receiver work

Paula exposes its serializable [`PaulaPins` state](../../../crates/paula/src/pins.rs)
as `paula.pins`. The same module provides the pin input methods. Registers,
mutation queues and UART engine state belong to their own modules.

`pins.incoming` holds routed values until `sample_input_pins()` applies them
at the next input phase. Delivered active-low INT2/INT3/INT6 levels default
high and survive snapshots separately from INTREQ. Paula samples them after
due register writes, without inserting synthetic register mutations.
The decoded POT counters still use a separate model bridge that adds no
physical pins.

In the [machine loop's connector phase](Machine%20Loop.md#captured-connector-transport-and-pending-bus-words),
the coordinator captures `pins.dmal_output_high` and drives Agnus's DMAL input
before the next subsystem step. `pins.rga_strobe` receives all four
sync addresses at the same capture phase. [Paula's RGA receiver](#rga-synchronization-and-vertb)
handles their local effects. A held RGA/data output enters its named AUDxDAT
or DSKDAT queue only after acceptance, with no further motherboard delay.

The [DMA protocol](DMA.md#paula-request-framing-and-state-ownership) explains
how Paula generates the request frame and how Agnus decodes it.

The [UART contract](#uart-reconstruction-contract) describes the disconnected
serial connector and deferred device work.

`pins.disk_read_high` receives the drive's raw read line.
`pins.disk_write_high` and `pins.disk_write_enable` drive the modeled
Gary/buffered connector output. The raw track buffers belong to the drive
and are separate from these pins.

The [connector transport test](../../../crates/machine_loop/tests/test_signal_transport.rs)
(`disk_data_gate_and_controller_output_direction_reach_connector_inputs`)
publishes a low drive READ level and directly sets Paula's write data low
and write enable active. On PAL and NTSC it checks that Paula's read input
and the connector's write data and active-low write enable inputs stay high
after the first CCK and go low after the second. It then checks that the
connector's write enable is high two CCK after the test disables writing.
The fixture uses no disk image and transfers no media. The test also checks
that drive 0 reports no inserted disk and Paula's FIFO is empty.

Before sampling digital POT buttons, the model delivers committed POTGO
data and direction back to the game connector at the existing phase.
`receive_pot_inputs` accepts the current button levels before engine work
without keeping an extra copy for a later CCK. The earlier decoded POT counters still use
a separate captured bridge.
The POTGO output projection describes the outgoing levels. Digital pin
response, analog counting and internal disk behavior need separate checks.

Snapshots preserve all delivered input and output levels and all pending
receiver register events. Construction and reset initialize released
lines. Reset also cancels pending requests. Transport latency and
receiver-local processing have separate timing. The CCK boundary defines
the model phase. The boundary alone gives no measurement of unknown
silicon, CDAC, or analog delays.

## Reconstructed disk engine contract

HRM Chapter 8 Disk DMA Channel Control and Appendix A govern the
reconstructed controller. Paula assembles the incoming active-low
transition stream and owns the three-word FIFO, the byte-ready status
that clears on a read, sync comparison, two-write arming, and word count.
It encodes three direction and request pairs on DMAL. Agnus supplies all
memory addresses.

During a read, the controller contract counts a complete incoming word when
the two-write `DSKLEN` start is active, `DMAEN` and `DSKEN` are set in Paula's
`DMACON` bits, the block still needs input, synchronization permits it and
the FIFO has room. If the FIFO is empty when the last word assembles, Paula
omits that word and requests the
disk-block interrupt (DSKBLK) immediately. If earlier words are still
queued, it accepts the last word and closes input to the block. Paula
continues to request slots until RAM has accepted every queued word in
order, then requests DSKBLK. In either case, byte and sync detection continue.
The [final-word reference notes](Platform%20Quirks%20and%20Invariants%20Catalog.md#final-word-of-a-disk-read)
describe the two cases.

The current implementation stores an outstanding count that includes queued
words. `queue_disk_read_word` subtracts the FIFO depth to find how many more
words to admit, so the resulting input count falls as words enter the FIFO.
`take_disk_dma_word` decrements the stored count and removes one queued word
when RAM accepts it. This leaves the derived input count as it was. Dropping
the final word with an empty FIFO decrements the stored count immediately.
[Current disk engine](../../../crates/paula/src/disk.rs)

Monahan's 8364R7 reconstruction identifies the signal that marks a zero DMA
count and places zero count by the time the final word finishes assembling.
To check the exact timing, align that signal with assembly of the final
word and its later transfer to RAM in a read with earlier words still queued
at assembly. `DSKLEN` is write-only. The measured RAM transfer and DSKBLK
show when the word reached RAM and when Paula signaled that the block had finished.
[8364R7 analysis, section 6.3](https://www.techtravels.org/wp-content/uploads/2026/08/Inside_Paulas_Floppy_Controller_Part_I.pdf?v=20260904#page=39)

Agnus advances the pointer for each word actually written to RAM from
DSKDATR. During a disk write, Agnus fetches the word from RAM and delivers
it through DSKDAT. Paula counts words accepted into its write FIFO,
requests DSKBLK at zero, and finishes serializing the buffered words.

With WORDSYNC enabled, Paula waits for the first DSKSYNC match and starts
read DMA with the following word. Each later match sets the boundary for
the next word. A word completed by a later match follows the same DMA count and FIFO rules.
If it ends between word boundaries, Paula discards the partial word.
If a read starts on the first of two consecutive `$4489` sync marks,
the second mark is the first word that disk DMA can transfer.
[HRM Chapter 8, DSKSYNC](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md#dsksync--disk-input-synchronizer)
and [Inside Paula's Floppy Controller, Part I, section 4.9 and Figure 4-4](https://www.techtravels.org/wp-content/uploads/2026/08/Inside_Paulas_Floppy_Controller_Part_I.pdf?v=20260904#page=28)

Each match can request DSKSYN even when WORDSYNC is disabled. MSBSYNC skips
zero bits before each byte's leading one. DSKBYTR.DMAON requires the
armed/active engine and both DMACON gates.

The CCK-level data separator uses nominal seven-clock fast and fourteen-clock
slow bit cells. A falling read pulse re-anchors the cell, and the separator
samples near its center. The model handles deterministic inputs. Analog PLL
calibration and decoding from flux media are outside its scope. If the FIFO
overflows, Paula keeps the buffered words and discards the newly completed
word without counting it. Sub-CCK precompensation and the manual's
reported loss of the final write bits remain uncalibrated. ADKCON retains
the precompensation control bits. The model provides no measurement of pulse shifts.

Paula transfers raw MFM words. The GUI's image codec handles sector
encoding and decoding. The machine loop delivers each drive READ DATA pulse
to `DKRD` on the next CCK. Spindle rotation can place equally spaced transitions
different numbers of CCKs apart. The same separator recovers the bits from
both synthesized sectors and raw tracks. It also recovers zero bits when
no pulse arrives for a cell. Paula sets `DSKBYTR.DSKBYT` after assembling
eight bits. The ready time depends on the pulse pattern and recovered phase.
[Floppy reads](Floppy.md#autonomous-adf-reads-and-continuation)

The write serializer takes the selected period from ADKCON and advances
by seven CCKs in FAST mode or fourteen in slow mode. The drive records the
actual angular position of each accepted pulse, using the same full-turn
track grid as synthesized reads and retaining pulses between its crossings.
[Disk cell timing and evidence](Platform%20Quirks%20and%20Invariants%20Catalog.md#disk-cell-timing-for-synthesized-tracks)

The [floppy drive](Floppy.md#spindle-heads-and-magnetic-recording) observes the
physical READ and write samples for the player's activity light.

## References

- [Replacement Paula](../../../ref_src/amiga_replacement_project/paula/Paula.v): Reference model for sync decoding and the VERTB edge; not a silicon timing measurement.
- [HRM Appendix A](../Reference/Hardware%20Reference%20Manual/09%20-%20Appendix%20A%20-%20Register%20Summary%20%28Alphabetical%29.md#strequ-strhor-strlong-strvbl): Documented refresh-slot roles and chip listings for the sync addresses.
- [Machine Loop](Machine%20Loop.md#captured-connector-transport-and-pending-bus-words) and [signal catalog](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md#three-reference-comparison-and-selected-transport): Physical connections, selected transport phases and the limits of the three reference models.

- [General Architecture](General%20Architecture.md): Places Paula in the machine and shows its component relationships.
- [`crates/paula/src/paula.rs`](../../../crates/paula/src/paula.rs): Living implementation of Paula's state and coordination.
- [Register matrix](Custom%20Chip%20Register%20Ownership%20and%20Access%20Matrix.md): Hardware meanings, access classes and current per-recipient delays.
- [Hardware Reference Manual, Chapter 8](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md): Serial register/bit protocol, disk controls and POT input/output behavior.
- [`paula/pins.rs`](../../../crates/paula/src/pins.rs): Serializable motherboard-facing signal state and its input boundary.

---
title: "Agnus DMA Scheduling"
aliases: ["DMA", "DMA Scheduler", "DMA Arbitration"]
tags: ["amiga", "design", "dma", "agnus", "scheduling"]
category: "Design"
subsystem: "agnus"
status: "draft"
created: 2026-09-19
updated: 2026-12-04
related: ["[Agnus.md](Agnus.md)", "[Denise.md](Denise.md)", "[Paula.md](Paula.md)", "[MemoryBus.md](MemoryBus.md)", "[Cross-Chip Signals and Action Dispatch Catalog.md](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md)"]
tracked_paths:
  - "crates/agnus/src/dma.rs"
  - "crates/agnus/src/dma_audio.rs"
  - "crates/agnus/src/dma_disk.rs"
  - "crates/agnus/src/dma_sprite.rs"
  - "crates/agnus/tests/test_dma_arbitration.rs"
  - "crates/agnus/tests/test_bitplane_scanlines.rs"
---
# Agnus DMA Scheduling

The DMA scheduler in [Agnus](Agnus.md) decides which requester can use each
available slot on the Chip RAM bus that Agnus shares with the CPU.

For a DMA transfer, Agnus drives the memory address on the Chip RAM address
bus and selects a register on its internal register address
(RGA) bus. The emulator carries DMA selection signals and register strobes
over modeled electrical connections. The selected chip recognizes its signal
and latches or supplies the word on the shared data bus.

The [MemoryBus specification](MemoryBus.md) explains how the CPU waits when
DMA uses the bus. The [cross-chip signal catalog](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md)
describes the connections between chips.

## From an opportunity to a transfer

Paula signals pending audio and disk work on `DMAL`. Agnus identifies a
channel's slot from the current Color Clock (CCK) position. For bitplanes and
sprites, Agnus also checks the display state. Refresh follows its own schedule.
At each CCK, Agnus samples the input from the preceding CCK and uses the
committed `DMACON` bits, pending register deliveries and bus priority to choose
one owner. The grant assigns the slot. The RAM read or write moves the word
and determines when the DMA pointer advances. A slot without a grant to its
scheduled channel can go to the next requester whose conditions are met.

An audio request depends on the DMA enables that Paula and Agnus each retain
from a shared `DMACON` write.

| Stage | Paula | Agnus |
| :--- | :--- | :--- |
| `DMACON` write | Retains only `DMAEN`, `DSKEN`, and `AUD0EN`–`AUD3EN` from the shared register bus for its audio and disk DMA control. | Latches the full `DMACON` state for DMA control. |
| Audio DMA request and grant | When a channel needs data, asserts its request on `DMAL` only if `DMAEN` and that channel's `AUDxEN` are enabled in Paula's retained control bits. | At the channel's assigned CCK, grants its decoded request if `DMAEN` and `AUDxEN` are set in Agnus's committed `DMACON` and no earlier DMA word awaits delivery through the shared register output. |

For display DMA, Denise and Agnus use different fields of the same display
window writes. Agnus schedules the fetch and sends the data to Denise.

| Stage | [Denise](Denise.md) | Agnus |
| :--- | :--- | :--- |
| `DMACON` write | Takes no action. | Latches the full `DMACON` state; `DMAEN`, `BPLEN`, and `SPREN` gate display DMA. |
| Display window write | Latches the horizontal fields of `DIWSTRT` and `DIWSTOP` for pixel clipping. | Latches their vertical fields to gate bitplane DMA by line. |
| Display fetch | Does not request DMA. | Uses the vertical display window and `DDFSTRT`/`DDFSTOP` horizontal fetch interval for bitplanes; sprite slots are scheduled separately. `DMAEN` and the relevant channel enable must also be set. |
| Data transfer | Latches the selected `BPLxDAT` or sprite register from the shared data bus. | Reads Chip RAM and selects the destination register on `RGA`. |

In this model, Agnus delivers the fetched word to Denise by selecting a
register on `RGA` and putting the word on the shared data bus. This completes
the transfer without a request from Denise or a separate grant signal. Paula
uses `DMAL` for its own requests.

When arbitration gives a channel a memory cycle, Agnus selects the Chip RAM
address and the register on the shared custom-chip bus. For display or audio
DMA, Chip RAM supplies a word and the selected circuit latches it. For disk
DMA, read and write refer to the disk. On a disk write, Agnus fetches a word
from Chip RAM for Paula's `DSKDAT` and advances the disk pointer on the fetch.
On a disk read, Paula supplies a word through `DSKDATR` for transfer to Chip
RAM. Agnus advances the disk pointer after Chip RAM accepts the word.
The responsible engine signals completion or a need for more data according
to its own rules. Refresh uses a memory slot without delivering a word to a
peripheral.

## Arbitration and complete-exchange requirements

The reconstructed engines must follow the hardware and protocol requirements
below. Verify that the engines meet these requirements even where earlier
engine code exists. Chapters 2-5 of the Hardware Reference Manual (HRM)
describe when each requester can use a slot and what completes a transfer.
The section on
[Blitter Operations and System DMA in HRM Chapter 6](../Reference/Hardware%20Reference%20Manual/06%20-%20Chapter%206%20-%20Blitter%20Hardware.md)
explains priority and bus sharing.

The reference-model slot coordinates below use the same horizontal CCK
convention as the existing scheduler. These coordinates locate transfer
opportunities. The bus edges within a CCK and the rules that decide which
components can use each opportunity need separate checks.

| User | When it can use a slot | Transfer and advancement | Retention / competing work |
| --- | --- | --- | --- |
| Refresh | Periodic four refresh opportunities, independent of software DMA enables. | Agnus supplies DRAM row strobes; no receiving peripheral word. | Highest reserved memory work. Null RGA and refresh strobes differ from data delivery. |
| Disk | `DMAEN` and `DSKEN` set in Agnus, a decoded disk request at `$07/$09/$0B`, and no pending `DSKDATR` slot or shared DMA register output. Paula requests read slots for words queued under its [read count and FIFO rules](Paula.md#reconstructed-disk-engine-contract), including while the FIFO drains after its input count reaches zero. It requests write slots while the remaining count and FIFO space permit. | Agnus writes each word from `DSKDATR` to Chip RAM or fetches a word for `DSKDAT`. Each RAM transfer advances the pointer. Paula's read count follows word assembly and FIFO admission. Its write count follows admission to the write FIFO. | Mounted media supplies raw read transitions and records Paula's serialized writes. [Drive operation](Floppy.md#spindle-heads-and-magnetic-recording) |
| Audio 0-3 | A decoded request, `DMAEN` and `AUDxEN` set in Agnus, and no pending shared DMA register output at the channel's assigned CCK. Reference positions `$0D/$0F/$11/$13`, one word per channel. | Agnus reads the active address, or the reload address when the request includes the restart bit, and selects `AUDxDAT`. Paula captures the word and advances its holding/count/reload state. Later sample output uses Paula's local timing. | A pending request survives until its matching transfer or a source-supported cancellation. Enabling alone must not fabricate a supplied word. Request snapshots and active-enable changes follow the channel transitions described in [Audio](Audio.md). |
| Sprites 0-7 | Master/SPREN plus sprite vertical/control state; two word opportunities per sprite, reference odd positions `$15-$33`. | Agnus selects pointer and POS/CTL or DATA/DATB destination; RAM supplies distinct words; Denise captures selected latches. Pointer/state advance follows each granted word. | Display fetches can preempt a sprite opportunity under the documented display overlap conditions. Whether a missed opportunity is retried follows sprite state, not a motherboard queue invented by the coordinator. |
| Bitplanes | Master/BPLEN, vertical DIW state, horizontal DDF window, resolution and plane count. | Agnus fetches selected planes, advances their pointers and applies the appropriate odd/even modulo at the line's final block. BPLxDAT captures data in Denise; BPL1DAT's local load/arm sequence and pixel shifting occur later. | Display priority can steal CPU/Copper/Blitter slots, and under overlap can outrank sprites. No return request/grant wire from Denise. The reconstructed shifter and fetch engines retain distinct ownership. |
| Copper | Master/COPEN, fetch state and beam/Blitter WAIT condition permit instruction words. | Chip RAM -> Copper instruction latches inside Agnus; a permitted MOVE emits retained RGA/data for common bus issue. PC advancement and WAIT/SKIP are engine state. | Below reserved display/peripheral work, above Blitter/CPU. WAIT retains state; BFD controls whether Blitter completion participates. SKIP decides the next instruction, rather than sending a motherboard cancellation signal. |
| Blitter | `DMAEN` and `BLTEN` set in Agnus, an active channel needs a RAM cycle, and fixed DMA, display DMA and Copper leave the slot free. With `BLTPRI` clear and a CPU request still waiting after three counted denials, the CPU takes the next such slot. With `BLTPRI` set, the Blitter keeps its priority over the CPU. | Source RAM → A/B/C latches → local logic → D word → RAM, under Agnus address ownership. Each granted channel cycle advances its own pointer and count. Completion produces `INT3*`. | Local idle and pipeline work can proceed without a RAM transfer. |
| CPU | The CPU can access shared Chip RAM, Slow RAM or custom registers when DMA leaves the slot free. After a denial by DMA, Agnus considers the retained CPU request in later CCKs. | `MemoryBus` returns `Ready` for the accepted access. A shared-bus denial returns `WaitState` before any live-read effect or register write. The CPU holds its micro-step, address, data and direction while the rest of the machine advances. | A full custom-register write queue can also return `WaitState` without counting a DMA denial. Private RAM, ROM and peripheral accesses follow their own `MemoryBus` timing. |

The HRM assigns the CPU even cycles and explains how display DMA takes some
of them. Before matching an odd/even test from a source to an edge on the
original board, reconcile the FPGA clocks with the emulator's CCK coordinates.
The models show different behavior. Minimig explicitly offers extra CPU
opportunities and alters Blitter timing. vAmiga uses a schedule of bus owners.

PAL 8371 and NTSC 8370 share the rules for request and data ownership and bus
priority. Each model needs its own engine checks for line length, field
timing and the slots available at the end of a line. Copper and Blitter
dependencies stay within Agnus. Gary's BLIT/DBR memory-request role and
BLISS/BLS slowdown role use different signal directions.

This audio DMA example follows one word from Paula's request to the channel's
data register.

```mermaid
sequenceDiagram
    participant Paula
    participant Agnus
    participant RAM as Chip RAM
    participant Bus as Machine bus routing
    Paula->>Agnus: DMAL carries audio request and restart bit
    Note over Agnus: Identify slot from CCK.<br/>Check DMAEN, AUDxEN and pending output.
    alt Agnus grants the channel its slot
        Agnus->>RAM: Read active or reload address
        RAM-->>Agnus: Return one word
        Note over Agnus: Advance pointer.<br/>Retain word and AUDxDAT selection.
        Agnus->>Bus: Route retained RGA and data
        Bus->>Paula: Queue AUDxDAT write
        Paula-->>Bus: Accept the word
        Note over Bus,Paula: Queue overflow stops the owner.<br/>Accepted word commits after its capture delay.
    else No grant to the channel
        Note over Agnus: The request alone moves no word.<br/>The pointer stays in place.
    end
```

### Sprite control and data production

Agnus compares each sprite's committed nine-bit start and stop coordinates.
A start match sets the sprite's DMA-active state. A stop match clears it and
selects the next POS/CTL pair, allowing the sprite to be reused after a gap.
For active lines, Agnus selects DATA/DATB. Each grant reads exactly one word
and increments the OCS pointer. The existing delivery path holds the RGA/data
output until the receiver accepts it, preventing a later grant from replacing
the pending output. A missed slot leaves the pointer unchanged. Bitplane
fetches take priority where the slots overlap.

[HRM Chapter 4](../Reference/Hardware%20Reference%20Manual/04%20-%20Chapter%204%20-%20Sprite%20Hardware.md)
defines the stream of sprite control and data words and the blank line needed
for reuse. The initial control fetch uses PAL line 25 and NTSC line 19, both
provisional timing coordinates from the [local vAmiga Agnus model](../../../ref_src/vAmiga/Core/Components/Agnus/Agnus.cpp).
Sprite fetching is disabled on earlier vertical-blank lines. Software owns
the pointer reload values. A new field does not automatically restore an old
address. Subsequent comparisons use a mid-line POS/CTL change once it commits.
The receiver still gets each pending word once.

The [sprite DMA implementation](../../../crates/agnus/src/dma_sprite.rs) holds
the vertical latches and uses an eight-channel mask to track requests. It reuses the comparison result while the vertical
position, model control line and committed POS/CTL values stay the same.
An effective write invalidates the result. Reset and restore
rebuild it. The vertical latches update even when DMA is disabled or the
output is occupied. The current DMA enables and output availability gate the
mask independently. If the mask is empty, the implementation can return early
while preserving the fixed transfer opportunities.

## Paula request framing and state ownership

The reconstructed arbitration selects one bus owner before any Copper fetch.
When higher-priority work denies a CPU request, the production [MemoryBus](MemoryBus.md)
records the refusal and clears it when it accepts the access. The first
refusal starts the count. Later arbitration steps count the held request once
per CCK. A CPU grant or a cycle without a request clears the count. BLTPRI
lets the Blitter keep the slots it can use without yielding to the CPU. The
other DMA priorities still apply.

Paula generates the audio and disk requests. The [disk engine](Paula.md#reconstructed-disk-engine-contract)
counts words as it assembles them, so its read count can reach zero before the
final RAM grant.

Bitplane allocation follows HRM Figures 6-11 and 6-12. Each eight-CCK group
fetches one word per low-resolution plane or two per high-resolution plane.
In the retained DMA model, DDFSTOP requests a final complete group at the
next group boundary. If the comparison falls exactly on a boundary, that
boundary starts the final group. Modulo applies only to each plane's last
word in the final group. The Chapter 3 standard windows `$38/$D0` and
`$3C/$D4` consequently fetch 20 and 40 words per plane.

Workbench 1.3 also uses `$3C/$D0`. Ending the fetch with the group containing
the stop comparison gives each plane only 38 words. Each row then advances by
76 bytes instead of 80, and the image shifts farther on successive rows.
The final-group rule restores the native Workbench image and preserves the
`$38/$D0` Kickstart disk prompt. The rule follows [vAmiga's stop request and
tracking of the final fetch unit](../../../ref_src/vAmiga/Core/Components/Agnus/Sequencer/SequencerBpl.cpp).

The comparison establishes these reproduced firmware cases. The silicon phase
for unusual DDF combinations still needs hardware verification. The Chapter 3
register summary says H3 is respected only in hires. The selected reference
model handles a mid-group stop in both modes. That difference limits the
hardware claim, and the source manual is unchanged.

The [Copper](Copper.md#fetch-and-suspension-contract) has its own alternate
opportunities. It cannot fetch a word in a slot awarded to bitplanes.

On the board, the channels share an active-high **single DMAL wire** for DMA
requests. Addresses and data travel over other connections. RGA horizontal
strobes and related clocks establish the line reference for each request
frame. The first two frame positions are unused. Positions 2-7 form three
disk direction/request pairs, and positions 8-15 form four audio
restart/request pairs. The physical disk capture shows requests at 3/5/7 and
transfers four CCK later at 7/9/11. The analogous audio timing and restart
qualifiers come from reference models. The [request-position table](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md#paula-agnus-dma-request-timing)
identifies the sources for these timings and qualifiers.

The reconstructed protocol must follow the full sequence below.

1. Agnus supplies line synchronization. Paula's disk and audio engines hold
   their work and build request bits at the defined line phase. DMAL carries
   only the request information, with no memory addresses.
2. Machine Loop carries the DMAL level exposed by Paula to the Agnus input.
   The Agnus receiver uses the position relative to the line to identify the
   request. It retains the channel, direction and restart information until
   the matching transfer takes place.
3. Agnus checks the enables and arbitration, selects the owning pointer and
   RAM direction, and then drives the matching RGA code. The matching
   register and data transfer show when the selected device accepts it.
   The motherboard uses no additional grant wire.
4. For audio, the shared bus supplies AUDxDAT. For disk reads, Paula supplies
   the next queued word at the dummy early-read selection DSKDATR, and Agnus
   writes it to RAM. For disk writes, RAM supplies DSKDAT and Paula consumes
   it for serialization. A CPU read of the dummy address leaves the DMA
   operation untouched.
5. The responsible engines update the pointer, count, holding/full state and
   reload request only on their documented transitions. Reset cancels
   requests and unaccepted output. An enable change leaves words already
   accepted into a receiver queue in place, without duplicating or erasing
   them. The audio and disk engine enable rules govern unsatisfied requests.

| State | Authoritative owner |
| --- | --- |
| AUDxLC reload locations and active audio pointers | Agnus. The old audio object's bookkeeping is not a second permitted memory-address generator. |
| Audio length/reload/count, data/shift latches, request/restart conditions | Paula's audio engine. AUDxDR/AUDxDSR are logical conditions encoded on DMAL, not separate external wires. |
| Disk RAM pointer | Agnus. |
| Disk arming/count/direction, data FIFO, sync/serialization and DMAL request state | Paula; drive mechanics and magnetic track state belong to the drive. The drive exposes raw transitions and sense levels; it does not own Paula registers or DMA words. |
| Bitplane/sprite pointers and fetch/control state | Agnus; Denise owns receiving latches and later pixel consumption. |
| Copper PC/instruction and Blitter channel pointers/latches/counts | Contained Agnus engines, not motherboard peer chips. |
| Encoded disk and audio request frame and its horizontal phase | Paula. |
| Incoming DMAL level and decoded requests | Agnus. |
| DMAL routing schedule | Machine Loop routes Paula's output to Agnus's input at the end of one CCK. Agnus samples the input at the start of the next. |

Paula generates four audio request/restart pairs from its channel state.
Agnus decodes the captured DMAL level and supplies AUDxDAT in the channel's
slot. It uses the reload address only when the request carries the restart
qualifier. An outstanding output blocks another fetch until the receiver
accepts it. In the current CCK model, a line strobe at HPOS 2 supplies
request-frame position 2. Positions 0/1 are zero. The following CCK input
phase captures each driven bit, preserving request positions 9/11/13/15
and transfer positions 13/15/17/19. This alignment comes from the model.
Agnus increments the pointer on the fetch. Paula advances the length and
sample state when the receiver commits AUDxDAT.

STREQU, STRVBL and STRHOR each capture a new request frame, so audio and
disk DMA continue during vertical blanking. STRLONG leaves the active frame
and phase unchanged. The approved [Paula receiver model](Paula.md#rga-synchronization-and-vertb)
also derives VERTB on entry into STREQU. The motherboard route carries no
decoded vertical event.

Disk requests encode FIFO availability and direction in the same frame. A read
of one, two or three words requests the last one, two or three slots,
respectively, as in the captured A500 frame. For a disk read, Paula supplies
a word and RAM accepts it before Agnus advances DSKPT. For a disk write, Agnus
advances DSKPT when it fetches the word into the retained common output. Audio
and sprite tests and deterministic disk exchange tests cover the corresponding
paths and continuation from snapshots. The working bitplane and Copper paths
use their existing queues.

The [floppy drive](Floppy.md#autonomous-adf-reads-and-continuation) reads timed
transitions from its prepared magnetic tracks and supplies them through the same
connector. The [native disk verification plan](../../../ROADMAP.md#native-disk-verification)
calls for booting original disk programs, observing the exchanges they initiate,
and comparing their output with reference results.

## References

- The [three-reference signal comparison](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md#three-reference-comparison-and-selected-transport) accounts for revisions and records physical DMAL encoding, source identities and missing internal reactions.
- The [machine input and register-delivery phases](Machine%20Loop.md#captured-connector-transport-and-pending-bus-words) explain how the machine carries signals and handles pending transfers across save and restore. This page describes the engine protocols.
- The technical reference describes Agnus address generation and DMA signals. [Fat Agnus technical reference](../Reference/A500%20A2000%20Technical%20Reference%20Manual/11%20-%20Section%206%20-%20Fat%20Agnus%20Chip.md)
- The playfield chapter describes bitplane DMA and display data fetch. [Amiga Hardware Reference Manual, Chapter 3](../Reference/Hardware%20Reference%20Manual/03%20-%20Chapter%203%20-%20Playfield%20Hardware.md)
- The sprite chapter describes DMA channels and automatic fetches. [Amiga Hardware Reference Manual, Chapter 4](../Reference/Hardware%20Reference%20Manual/04%20-%20Chapter%204%20-%20Sprite%20Hardware.md)
- The audio chapter describes channel enables and DMA requests. [Amiga Hardware Reference Manual, Chapter 5](../Reference/Hardware%20Reference%20Manual/05%20-%20Chapter%205%20-%20Audio%20Hardware.md)
- The Blitter chapter explains allocated memory opportunities and bus priority. [Amiga Hardware Reference Manual, Chapter 6](../Reference/Hardware%20Reference%20Manual/06%20-%20Chapter%206%20-%20Blitter%20Hardware.md)
- The register summary identifies the chips selected by `DMACON` writes and `DMACONR` reads. [Amiga Hardware Reference Manual, Appendix B](../Reference/Hardware%20Reference%20Manual/10%20-%20Appendix%20B%20-%20Register%20Summary%20%28Address%20Order%29.md)
- The scheduler source implements the current arbitration model. [DMA scheduler source](../../../crates/agnus/src/dma.rs)
- The reference implementation shows `DMACON` gating and scheduled bitplane transfers. [vAmiga Agnus register handling](../../../ref_src/vAmiga/Core/Components/Agnus/AgnusRegs.cpp), [DMA events](../../../ref_src/vAmiga/Core/Components/Agnus/AgnusEvents.cpp)
- The reference model shows how a stop request relates to the final complete fetch group. [vAmiga bitplane sequencer](../../../ref_src/vAmiga/Core/Components/Agnus/Sequencer/SequencerBpl.cpp)

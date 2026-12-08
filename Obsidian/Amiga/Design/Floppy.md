---
title: "Amiga 500 Floppy Subsystem"
aliases: ["Floppy", "Floppy Drive"]
tags: ["amiga", "design", "floppy", "disk"]
category: "Design"
subsystem: "floppy"
status: "active"
created: 2026-09-06
updated: 2026-12-08
related: ["[CIA.md](CIA.md)", "[Paula.md](Paula.md)", "[Agnus.md](Agnus.md)", "[DMA.md](DMA.md)", "[MemoryBus.md](MemoryBus.md)", "[Machine Loop.md](Machine%20Loop.md)"]
tracked_paths:
  - "crates/floppy"
  - "crates/save_state/src/disk_image.rs"
  - "crates/save_state/src/disk_image"
---

# Amiga 500 Floppy Subsystem

A floppy drive reads and writes removable magnetic disks. The emulator's
drive model works with the chips that own the disk registers and keeps no
copies of those registers. See the
[floppy crate](../../../crates/floppy/src/floppy.rs).

[CIA-B](CIA.md) controls the drive, [CIA-A](CIA.md) receives its status, and
[Paula](Paula.md) owns disk data and control registers. [Agnus](Agnus.md) owns
the disk DMA addresses and grants access to the bus. The
[memory bus](MemoryBus.md) and [machine loop](Machine%20Loop.md) route register
accesses and signals between components. The floppy component makes no direct
changes to other chips.

## From a disk track to Chip RAM

The drive supplies a serial stream of magnetic transitions from the selected
track. For normally encoded MFM data, a clock bit precedes each data bit.
The clock bit is one only when both the preceding and current data bits are
zero. These clock bits make the raw track stream larger than the sector data
it represents. Amiga sector sync words are inserted as raw patterns.
Paula's disk circuitry recovers the timed bitstream, groups it into words
and can detect a selected synchronization pattern. A normal disk read transfers
the **raw MFM-encoded words** into a Chip RAM buffer. The hardware leaves the
stream encoded. Once the transfer finishes, software on the CPU interprets
the encoding, locates the AmigaDOS sectors and checks their contents. It may
use the Blitter to help process the encoded data.

Software starts the read with two `DSKLEN` writes with its DMA enable bit set.
Paula accepts complete words for DMA while the read is active, `DMAEN` and
`DSKEN` are set in Paula's `DMACON` bits, the block still needs input, and the
three-word FIFO has room. With `WORDSYNC` set, the first `DSKSYNC` match opens
input at the next word. A match can request the separate sync interrupt even
with `WORDSYNC` clear.

When [Agnus](Agnus.md) grants a disk DMA read slot, Paula supplies the oldest
queued word and Agnus writes it to Chip RAM. The write advances the disk
pointer. The [Paula disk engine](Paula.md#reconstructed-disk-engine-contract)
requests the `DSKBLK` interrupt when the input count reaches zero and the FIFO
is empty.
If the FIFO is empty when the last input word assembles, Paula drops that word
and leaves its RAM destination untouched. If earlier words are waiting and
the FIFO has room, Paula queues the last word and delivers it before requesting
`DSKBLK`.

When writing a track, Agnus fetches raw encoded words from Chip RAM. Paula
counts them as they enter its write FIFO and requests `DSKBLK` when that count
reaches zero. It continues sending the buffered words to the drive. The [DMA specification](DMA.md)
describes the bus grants. The [CIA specification](CIA.md) describes the
drive-control and status pins.

## Drive control and deterministic connector boundary

The serializable [`FloppyPins` state](../../../crates/floppy/src/pins.rs), exposed as `floppy.pins`,
holds raw data, write gate and INDEX levels separately from drive mechanics
and host-supplied image buffers.

CIA-B's committed PB7/SEL3-0/PB2/PB1/PB0 levels control the motor, drive
selection, side, direction and STEP. The motherboard captures the effective
pin levels, including timer PB6/PB7 overrides, in `pins.incoming`. Before
engine work, the controller samples them into `pins.control_input`. A bit
configured as input releases high. The controller keeps the previous pin
levels so it can distinguish a selection or step edge from a held level.
Drive ready, track-zero, write-protect and change sense return on CIA-A
PA5-PA2, separately from data bytes and DMA. On selection, the drive latches the MOTOR level already on the connector.
Software sets direction before driving STEP low. When the delivered STEP
level rises from low to high on CIA-B PB0, the selected drive acknowledges
CHANGE if a disk is present and starts head travel in the delivered direction
if it can move. The service manual describes the [STEP and CHANGE signals on page 2-4](https://markfixesstuff.com/wp-content/uploads/2026/11/Commodore-Amiga-2000-Service-Manual-Main-Unit-1989.pdf#page=78)
and gives [head-positioning timing on page 2-8](https://markfixesstuff.com/wp-content/uploads/2026/11/Commodore-Amiga-2000-Service-Manual-Main-Unit-1989.pdf#page=82).

SIDE selects the surface. A low level from a
selected sense output takes precedence over a high level. The motherboard
captures control delivery and the resulting status return as separate hops.
The controller publishes the combined status once after construction or
reset. At later captures it publishes only a change from the last captured
levels. If several drive changes occur before capture, only their final
combined levels count. Reading the current status leaves capture pending.
HRM Chapter 8 Table 8-5 requires separate writes to establish MOTOR before
the selection edge that latches it. The transport regression tests preserve
that setup sequence.

`pins.index_high` carries the drive's active-low INDEX output to CIA-B FLAG.
The model keeps it separate from serial CD and does not generate it from a
fixed arbitrary scanline count. `pins.read_data_high` reaches Paula's raw
disk input. Gary and the buffers route Paula's write data and asserted write
enable to `pins.write_data_high` and active-low `pins.write_enable_high`.
The [machine phase](Machine%20Loop.md#captured-connector-transport-and-pending-bus-words)
captures those levels and delivers them before the next receiver step.
S4/S7 in the [signal catalog](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md)
establish the buffering and polarity. Electrical rise times remain unknown.

The controller serializes sampled connector levels and its own incoming inputs.
Electronic reset cancels pending edges, releases the write gate and stops motors.
It retains mounted media, write protection, disk-change state, head cylinder
and angular position. The host handles insertion and ejection separately. Cold, warm and
guest RESET use that same drive contract.

## Physical drive attachment and discovery

On the physical drive, `DSKMOTOR*` also controls the front activity light
([HRM Chapter 8, Table 8-5](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md#table-8-5-disk-subsystem)).
For the [GUI activity indicator](Application/GUI.md), the controller remembers
which drives began moving to another cylinder, emitted a READ pulse or wrote
an angular sample. It records each drive's own pulse before combining connector
outputs. Each accepted write counts even when it clears a pulse, repeats a
value, or the host has disabled the recording observer. The bits remain set
until collection and clear on electronic reset or restoration.

DF0 is the internal drive. DF1 through DF3 can be connected with or without
media. A disconnected drive supplies no data, INDEX or sense output. A
connected external DD drive identifies itself even when empty. To read its
ID, software first initializes it with motor-on/off, then performs 32
select/read/deselect cycles on READY, most significant bit first. The
inverted stream is `$FFFFFFFF` for a standard Amiga DD drive and `$00000000`
when no drive is connected. See the [Technical Reference Manual, external disk identification](../Reference/A500%20A2000%20Technical%20Reference%20Manual/01%20-%20Section%201%20Summary%20of%20Differences.md#external-disk-connector-identification-mode).
All bits of the single supported external device ID are identical. When a
connected drive is selected with the motor off, it asserts READY whether or
not media is present, so the model needs no shifting state for that ID. With
the motor on, READY requires inserted media and nominal spindle speed.
Attachments persist in snapshots and through reset.

## Autonomous ADF reads and continuation

A disk-image adapter outside the emulated drive checks the signature and
validates the complete image before preparing tracks for insertion. An ordinary
DD ADF supplies 901,120 sector bytes.
A UAE-1ADF Extended ADF can mix normal sector tracks and single-revolution raw
tracks. The data follows the entire descriptor table. Each allocation includes
its padding. Raw bits run most significant bit first, up to the declared count.
An empty raw entry represents an unformatted surface. The drive receives
prepared magnetic tracks for surfaces 0 through 159. Each track represents
transition positions relative to INDEX, with the timing needed for the drive
to reproduce them.
The disk-image adapter rejects the older UAE--ADF signature and unsupported
track representations. The [Extended ADF format reference](https://github.com/dirkwhoffmann/vAmiga/issues/440)
describes the format.

On a sector-backed track, each sector has four preamble bytes, two $4489 sync words, odd/even header and
label data, masked XOR checksums and odd/even payload. Clock bits carry the
preceding data bit across boundaries. Eleven 1,088-byte sectors and a 532-byte
gap form a circular 12,500-byte track. At 300 RPM the drive reads 500,000 raw cells per second.
The HRM FAST setting specifies two microseconds per cell.

## Spindle, heads and magnetic recording

The standard drive models the Chinon F-354E DD mechanism. The [1991 Commodore parts list](https://de.scribd.com/document/853133254/Commodore-ersatzteilliste-91) identifies the
A500 F-354E eject button as part 604130-18 and a Chinon 3.5-inch drive assembly
as part 312554-01. The [F-354E service data](https://markfixesstuff.com/wp-content/uploads/2026/11/Commodore-Amiga-2000-Service-Manual-Main-Unit-1989.pdf#page=120) specifies 300 RPM, 0.5 s
from power-on to ready, 3 ms track-to-track and 15 ms settling. The model
uses nominal values. The exact acceleration curve, stopping time and transient
head signals have no physical measurement here.

A stationary empty drive latches MOTOR on and waits for a disk. Inserting a
disk with MOTOR on, or latching MOTOR on with a disk already present, starts
the same linear acceleration from rest to operating speed in 500 ms. With
MOTOR off, insertion leaves a stationary drive at rest. The rule for starting
an empty drive follows the [generic Commodore interface description on page 2-4](https://markfixesstuff.com/wp-content/uploads/2026/11/Commodore-Amiga-2000-Service-Manual-Main-Unit-1989.pdf#page=78).

Turning the motor off decelerates the spindle linearly to rest in 80 ms
from full speed. The stopping time follows the [vAmiga comparison model](../../../ref_src/vAmiga/Core/Peripherals/Drive/FloppyDrive.cpp).
Reversing the motor command starts from the current speed. Inserting a disk preserves the current speed and
angle. A deselected drive continues moving. Selecting a drive with media at
operating speed can return READY immediately. Ejection releases media signals
while the spindle continues.

The drive applies delivered controls before updating spindle speed and the
timers for head travel, settling and read recovery for that CCK. Angular
motion uses the updated speed and retains its fractional carry. Between
observable events, the controller computes the same motion from the elapsed
CCKs. Each drive contributes its next physical action
to one array ordered by CCK and then by drive number. At the start of a CCK,
a delivered control or write-gate change updates the affected mechanisms
before they produce output for that clock. Drives due together complete their
work before the controller resolves the shared pins. On a quiet CCK the drive
step checks the first entry and reuses the connector levels. Writes still
sample every CCK under an open gate. A full turn at speed takes
one fifth of the configured PAL or NTSC color-clock frequency in CCK.
The head starts at cylinder zero. The spindle angle starts at the INDEX
origin, where sector zero begins on an ordinary ADF track. Each spindle
revolution opens the INDEX window when the angle returns to that origin,
including on raw tracks without sectors. The aperture covers 2,000 of the
100,000 cells, giving 4 ms low at full speed within the generic 1 to 8 ms
interface range. INDEX and the recorded transitions follow the same
angle during acceleration, coast and seeks. A raw track distributes its declared
bits evenly around the same turn. The trailing boundary of the last bit falls
at INDEX and bit zero follows it. The unused low bits in a final partial byte
have no angular positions. READ DATA pulses last one CCK.
[Drive interface timing](https://markfixesstuff.com/wp-content/uploads/2026/11/Commodore-Amiga-2000-Service-Manual-Main-Unit-1989.pdf#page=84)

A selected STEP acknowledges CHANGE when media is present, including at a
cylinder stop. A movement reaches the adjacent cylinder after 3 ms. TRACK0
follows that physical arrival. Each subsequent valid movement starts its own
travel and final 15 ms settling interval. The model ignores a further step
during travel. Software establishes direction separately and waits at least
18 ms before reversal. Fixed travel and settling times give repeatable reads.
The head supplies no recorded flux during travel or settling. This approximates
unmeasured transients. READY continues to indicate media and spindle speed.
During acceleration the head reads the medium at its current angular speed.

SIDE selects the other surface at the current cylinder. The model allows
100 us for read data after a side change and 1.2 ms after a write ends.
These are conservative read-recovery times from the [generic timing diagram](https://markfixesstuff.com/wp-content/uploads/2026/11/Commodore-Amiga-2000-Service-Manual-Main-Unit-1989.pdf#page=82).
Under the [HRM disk signal rules](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md#table-8-5-disk-subsystem), software keeps SIDE stable
for 100 us before writing and for 1.3 ms after writing.

An asserted write gate overwrites the angular interval swept by a selected,
settled head on writable media. Each active-low write pulse records a
transition and the intervening positions are erased. The drive retains the
position of each pulse to one CCK at nominal speed. This distinguishes
Paula's write clock from the spacing of an ADF's prepared cells. The
recorded interval may cross INDEX or end within a byte. All other positions
retain their previous transitions. The drive asserts active-low write
protection on CIA-A PA3 and leaves the raw track intact when the medium is
protected. Paula can finish disk DMA before the drive consumes the last write
signal. The controller's optional recording observer captures the drive, surface and
angular samples that the head writes, including erasures and repeated values.
It closes an observation when the physical write ends or before the drive's
medium or protection changes. Reset closes all open observations. The controller
queues the observations in the order the write gates close. Each entry preserves
the samples written and the magnetic surface as it was when that gate closed,
including when a later gate overwrites the same positions. A head change and
a subsequent reset can each close a gate on every selected drive in one CCK.

An observing session allocates fixed space for completed gates at startup.
The host can run for 96,000 CCKs between collections, enough for a full
PAL or NTSC field including playback's initial alignment. Each drive can
carry one open turn into that interval and add at most one sample per CCK.
Each new nonempty gate needs a descriptor and at least one sample. Four
samples fit in a byte, but even a one-sample gate occupies a whole byte.
The buffers therefore hold one descriptor and one packed full turn per
drive, plus one descriptor and one byte per drive per clock in the interval.

Collection returns closed gates in order with the old and new values at each
visited position, including erasures and unchanged values, and the track as it
was when each gate closed. It clears both buffers
for reuse and leaves open gates active. When playback adopts an observing
session, it detaches already completed gates before running the first frame.
Those observations remain first in collection order and the full buffer
capacity is available for new gates. Longer runs can continue while space
remains.
If the next gate cannot fit, the observer panics before appending either its
descriptor or its samples. The receiving session reuses its buffers across
loads. A session with observation disabled allocates neither buffer.

For a writable ordinary ADF, the disk-image adapter decodes the affected
sectors from the circular track. It checks the track and sector numbers and
both sector checksums before changing the payloads in the current ADF.
Unrelated sectors keep their file contents. The adapter uses the validated sector
number to locate each payload in the ADF. It ignores changes to sector labels
and physical layout without a message. Invalid or ambiguous sectors cannot
replace the file's data. The adapter leaves the ADF intact if the recording
changes no validated sector payload. The drive retains its mounted raw
tracks, including labels and recording phases, until ejection. Reinsertion
prepares tracks from the current ADF. [Player disk controls](Application/GUI.md)

For an Extended ADF the disk-image adapter projects the recorded transitions
onto the selected track's bit grid. Each pulse maps to the nearest trailing bit
boundary, with an exact tie assigned to the later boundary. Two pulses in the same bit,
including a pulse just outside the gate, cannot both fit. The host reports
the track and bit and preserves the latest committed image.
A populated raw entry keeps its length. A changed
normal or unformatted entry uses the nominal 100,000-bit grid. Publication
updates the recorded interval in the current file, extending the entry's
allocation when necessary. Other entries keep their descriptors, contents and
padding. The host writes the updated image bytes to the bound file. A write
with no representable change requires no publication.

## Durable disk images

Within a machine, at most one drive may mount a physical native disk file
or a given packaged browser disk at a time, including read-only mounts.
Native paths that resolve to the same physical file identify one disk.
The host checks the resulting assignments on startup, insertion or
replacement, Reset and load. Eject the disk from its current drive before
selecting it in another drive. Changing write protection leaves the current
drive's assignment in place.

The native owner reserves the disk file against a second writer for the
life of the mount, including when the player selects **Read only**. Windows uses
file sharing permissions that deny other writers and allow deletion or
rename. On Unix, another writer using the same advisory lock cannot acquire
it while the mount holds the reservation. The file must be readable to mount it.
Clearing **Read only** uses the reservation already held by the mount. It
still requires the current path to identify that file and the write
permission check to succeed. Write protection settles outstanding work and
keeps the reservation. Ejection, replacement and normal close settle work
before releasing it.

The native owner stages a complete updated image and atomically replaces
the bound file. It retains the reservation across publication, including
on the replacement file. If the bound path is missing or names a different
file, the owner rejects the operation and protects the mount. An external
rename can cause this on Windows because the mount shares delete access.

A packaged browser disk is identified by game, disk and base image SHA-256.
IndexedDB holds its complete current image, committed revision and the
identity of the publishing attempt. A committed image may differ in length
from the packaged base when the disk format permits it. For example, a valid
Extended ADF revision may grow to hold a larger track. Its packaged base
identity stays the same and normal disk format limits still apply.
Only a successful lookup without a record falls back to the embedded base.
An unreadable, malformed or incompatible
record preserves the stored bytes and rejects the requested read. The storage
owner reserves writable access across drives and tabs until outstanding
operations settle. A publication checks disk identity and the expected
revision in the same transaction that stores the new image.

The host preserves the order of completed qualifying recordings and publishes
all changes from one recording together. An empty recording needs no host
write. A browser write completes at transaction commit or abort. For a missing
acknowledgment, the owner checks the attempt identity and committed revision
before it settles the result when storage can establish it. An unresolved
result remains unknown. A stale completion cannot change another binding.

A confirmed failure preserves the latest committed image. The mounted surface
can still supply the pulses written by the guest. The owner reports the failed
attempt once and proceeds with later valid operations. A later write applies
only its own changed data to the committed image. Loss of writable access
protects the drive. [Storage feedback](Application/GUI.md#packaged-browser-game)

A full internal machine snapshot holds raw tracks and their pulse phases and
gaps. Durable player progress instead uses the latest committed image at load.
The owner prepares each saved drive before installation. It restores mechanics,
clock domain, sampled connector levels and queued deliveries without stepping
the machine or signaling an insertion. The native in-memory quicksave outside
a Library game also overlays samples already written during an open gate.
The next scheduled signal reaches the drive under current write protection.
[Save state restoration](Application/SaveState.md#player-progress)

[Paula](Paula.md#reconstructed-disk-engine-contract) owns data separation, the FIFO, synchronization and write serialization.

The [ADF integration tests](../../../crates/save_state/tests/test_adf_dma.rs) check successive DMA words, wrap
at INDEX and the completion clock after a mid-transfer restore. The [machine DMA tests](../../../crates/machine_loop/tests/test_floppy_media_dma.rs)
check RAM contention and reset with prepared tracks. The plan for
[native disk verification](../../../ROADMAP.md#native-disk-verification) calls for booting original
disk programs through Kickstart and comparing guest output with reference
results.

## References

- [Signal comparison](Cross-Chip%20Signals%20and%20Action%20Dispatch%20Catalog.md#three-reference-comparison-and-selected-transport) and [Machine Loop transport](Machine%20Loop.md#captured-connector-transport-and-pending-bus-words): Define captured connector ordering independently of drive mechanics.
- [Commodore disk format](https://amigadev.elowar.com/read/ADCD_2.1/Devices_Manual_guide/node015B.html): Original sector layout and odd/even organization.
- [vAmiga sector encoder](../../../ref_src/vAmiga/Core/RetroVault/Images/Encoders/AmigaEncoder.cpp): Independent format/checksum and boundary-clock comparison; its longer default track is not the selected 300 RPM model.

- [CIA.md](CIA.md): Drive control and status register ownership.
- [Paula.md](Paula.md): Disk data and control register ownership.
- [Agnus.md](Agnus.md): Disk DMA address generation and arbitration.
- [MemoryBus.md](MemoryBus.md) and [Machine Loop.md](Machine%20Loop.md): Register access and signal routing.
- [Amiga Hardware Reference Manual, Chapter 8](../Reference/Hardware%20Reference%20Manual/08%20-%20Chapter%208%20-%20Interface%20Hardware.md): Describes drive controls, raw MFM, synchronization, bidirectional disk DMA, and completion.
- [Disk-image adapter](../../../crates/save_state/src/disk_image.rs) prepares magnetic tracks and merges completed recordings into current image bytes.
- [Floppy implementation](../../../crates/floppy/src/floppy.rs): Drive state and integration behavior.
- [`floppy/pins.rs`](../../../crates/floppy/src/pins.rs): Serializable motherboard-facing signal state and its input boundary.

---
title: "Amiga 500 Floppy Subsystem"
aliases: ["Floppy", "Floppy Drive"]
tags: ["amiga", "design", "floppy", "disk"]
category: "Design"
subsystem: "floppy"
status: "active"
created: 2026-09-06
updated: 2026-12-15
related: ["[CIA.md](CIA.md)", "[Paula.md](Paula.md)", "[Agnus.md](Agnus.md)", "[DMA.md](DMA.md)", "[MemoryBus.md](MemoryBus.md)", "[Machine Loop.md](Machine%20Loop.md)"]
tracked_paths:
  - "crates/floppy"
  - "crates/floppy_image"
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

The `floppy_image` crate checks the signature and validates the complete
image before preparing tracks for insertion. An ordinary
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

On a sector-backed track, each sector has four preamble bytes, two $4489 sync
words, odd/even header and label data, masked XOR checksums and odd/even payload.
Clock bits carry the preceding data bit across boundaries. The codec packs the
eleven 1,088-byte sectors and the MFM gap with the first bit in the high bit of
the first byte. Sector zero's preamble comes first.

At 300 RPM a turn takes 709,379 CCKs in PAL or 715,909 CCKs in NTSC. The
codec keeps the number of complete nominal seven-CCK cells that fit in a turn
and fills the positions after the sectors with the MFM gap. The drive spaces
these cells evenly over the entire turn, starting at INDEX. The PAL final byte
uses only its three high bits.

| Standard | Cells per turn | First and last trailing boundary after INDEX | Packed bytes per surface | Packed bytes for 160 surfaces |
| --- | ---: | ---: | ---: | ---: |
| PAL | 101,339 | 8 and 709,379 CCKs | 12,668 | 2,026,880 |
| NTSC | 102,272 | 8 and 715,909 CCKs | 12,784 | 2,045,440 |

[Disk cell timing and evidence](Platform%20Quirks%20and%20Invariants%20Catalog.md#disk-cell-timing-for-synthesized-tracks)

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
origin. Each revolution opens the INDEX window when the angle returns to
the origin, including on raw tracks without sectors. The aperture covers one fiftieth of a turn, giving 4 ms low
at full speed within the generic 1 to 8 ms interface range. INDEX and the
recorded transitions follow the same angle during acceleration, coast and seeks.

Untouched sector-backed and raw tracks distribute their meaningful cells
evenly around the turn. For a track with N cells, cell k ends at fraction k/N
of the turn, counting from one. The drive emits a pulse for a one on the first
CCK that reaches or passes that angle. The last cell ends at the next INDEX.
Crossings use the same spindle angle throughout the turn. At steady speed,
the first crossing of cell k is the ceiling of k times the turn period divided
by N. Several transitions reached on the same CCK produce one connector pulse.
An untouched raw surface uses its declared count, even when it equals the
sector-backed count. The unused low bits of a partial byte have no angular
positions. An unformatted or missing surface starts with no transitions
and occupies no track payload. READ DATA pulses last one CCK. The machine
loop delivers the level to Paula on the next CCK.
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
position of each pulse to one CCK at nominal speed. The interval may cross
INDEX or end within a byte. Pulses outside the swept interval survive, even
when they would map to the same image bit as a new pulse. The drive asserts
active-low write protection on CIA-A PA3 and leaves protected media intact.

Synthesized tracks and recordings use the same local track grid. It spaces
the nominal number of cells evenly over the turn, with the last cell ending
at INDEX. The write gate starts overwriting at the actual angle of the
first accepted sample. Pulses at cell crossings go in the packed cells.
The drive stores pulses between crossings at their exact angular positions.
A sector-backed track keeps the positions of its surviving pulses when
written. If a sector-backed track was prepared for the other clock, the GUI
warns and the mount proceeds. Before installation the drive adapts the track
to its local turn, keeping the pulse positions that fit within that turn as
exact clock offsets.

On the first accepted write to a populated raw surface, the drive keeps
the prefix that fits on the local grid and discards bits beyond it. If the
prefix ends before the grid ends, the drive appends MFM-encoded data zeroes,
with clock and data pairs aligned from INDEX. When the prefix ends in a
clock bit, the next bit is zero data. When it ends in a data bit, that bit
determines the next clock bit. A raw track with exactly the local bit count
also adopts this representation. A silent surface stays silent outside
the write.

The drive keeps the spindle angle, fractional rotation, speed, head and
next INDEX edge while it changes the track's timing. It then applies the
accepted pulse or erasure at the actual angular position. An equal-value
sample also qualifies. Opening the gate without an accepted sample leaves
the track in its original form. The change concerns only the written
surface and needs no recording observer.

The recording observer closes a write when the physical gate goes inactive,
the head addresses a different track, or the drive otherwise ceases to be
eligible to write. Reset closes all open writes. Ejection and loss of write
access also close the affected write. The controller captures the old track
before a host command replaces its medium. Paula's DMA can finish before the serializer
drains. DMA completion, a gap between pulses or a motor-off command alone
can occur while the write continues. A head change and a subsequent reset
can each close a write on every selected drive in one CCK.

A write that changes a track produces one immutable version at closure. The
version contains the actual angular positions of the magnetic impulses over a
full turn, including the untouched arc. An erased impulse is absent at its
former position. The snapshot identifies the original mount, disk, drive and
track. A later write to the same track has its own version. The worker sends
the waiting snapshots in closure order at field end, even when it skips the
picture. A stop also sends waiting snapshots before any further
CCKs. If a command closes a write while execution is stopped, the worker
sends the snapshot while stopped. An open write may span fields or a Pause and
contributes a snapshot only when it closes with a changed track.

An observing session reserves space outside emulated clocks for two runs
of up to 72,000 CCK each and an open turn carried in on each drive. Each
drive can start one nonempty recording per CCK. A head change followed
by reset can close one old and one new recording per drive in the same
clock. An open recording retains the first former value at each visited
position, including erasures, equal values and revisits across INDEX.
The mounted track holds the latest written values.

A closure appends the visited interval and its former values to the
reserved storage. An append that exceeds the reservation stops emulation
with an error. When a caller collects the closed recordings outside the
emulated clock loop, the observer works backward from the mounted surface,
undoing the open write and then each closed write. It retains the values at
each closure so the consumer can read the exact versions in closure order.
Exchange requests collection at field end or an earlier stop. In ordinary
playback, a field extended by the guest keeps its closed recordings attached
until one of those events. Tests and other direct callers collect explicitly.
Collection keeps open recordings in place. If playback adopts an observing
session, previously detached observations arrive first.

Each writable drive also reserves buffers for the surfaces its head
can reach over the two-field interval used for sizing. SIDE can switch
immediately. A move to another cylinder takes at least the head travel
time. Reset can cancel pending travel and clear settling after arrival.
A first write draws on the reserve if the surface needs local packed cells
or an off-grid pulse buffer. Explicit collection and host media changes
refill used buffers and release retired raw storage outside emulated clocks.
The drive uses these physical buffers when observation is disabled, without
reserving any observer storage.

For a writable ordinary ADF, the disk-image adapter decodes sectors from the
complete circular track. It checks track and sector numbers and both sector
checksums before changing payloads in the current ADF. The validated sector
number locates each payload. Invalid or ambiguous sectors leave their file
data intact, and sectors outside the accepted update keep their file contents.
The format discards changes to sector labels and physical layout silently.
If no validated sector payload changes, the ADF stays intact. The drive
retains its mounted raw tracks, labels and recording phases until ejection.
Reinsertion prepares tracks from the current ADF. [Player disk controls](Application/GUI.md)

For an Extended ADF the disk-image adapter copies pulses already at cell
crossings into the corresponding file bits. It maps each other pulse to the
nearest trailing bit boundary, with an exact tie assigned to the later
boundary. If two pulses map to the same bit, including across the edge of a
written interval, the host reports the track and bit and retains the latest
committed image. For a changed track, the codec writes a type 1 descriptor
with the local cell count. On the next mount a type 1 descriptor
uses uniform raw spacing over the receiving drive's turn. The codec
reuses sufficient allocations and grows smaller ones to an even byte
length, shifting following payloads. In a partially used last byte it
replaces only the meaningful high bits. It preserves unused low bits
that had storage already and gives newly allocated padding zeroes.
Other descriptors, image data and padding keep their prior contents.
When the snapshot has no representable change, the image stays intact.

## Durable disk images

Within a machine, at most one drive may mount a physical native disk file
or a given packaged browser disk at a time, including read-only mounts.
Native paths that resolve to the same physical file identify one disk.
The host checks the resulting assignments on startup, insertion or
replacement, Reset and load. Eject the disk from its current drive before
selecting it in another drive. Changing write protection leaves the current
drive's assignment in place.

The native host reserves the disk file against a second writer for the
life of the mount, including when the player selects **Read only**. Windows uses
file sharing permissions that deny other writers and allow deletion or
rename. On Unix, another writer using the same advisory lock cannot acquire
it while the mount holds the reservation. The file must be readable to mount it.
Clearing **Read only** uses the reservation already held by the mount. It
still requires the current path to identify that file and the write
permission check to succeed.

On either host, changing write protection settles outstanding recordings and
keeps any reservation that the new protection setting still requires. Normal
shutdown settles outstanding recordings before releasing the affected
reservations. A settlement requirement delays the dependent operation while
normal CCK cadence and an independent **Pause** follow their usual rules.
Plain **Eject** follows the normal ejection sequence at the worker's usual
command cadence. It invalidates the mount as the disk leaves the drive, so
the host can release its reservation while recordings are outstanding.

A replacement may complete while an attempt for the old disk is pending.
The worker confirms ejection before the host looks up or reads the replacement.
The GUI host layer validates the ADF with `floppy_image` and prepares
packed tracks for the receiving machine's video standard. Exchange carries
the tracks and their timing with the disk identity. The GUI retains the
source bytes needed for saves, restore and write-back. If lookup, access or
format validation fails, the drive stays empty and protected. An already
committed write remains on the original
target. Pending work may publish there only while the original authorization
and binding are valid. A stale event or completion retains the old drive and
disk identity and can never write to or change the replacement binding.

The native host stages a complete updated image and atomically replaces
the bound file. It retains the reservation across publication, including
on the replacement file. If the bound path is missing or names a different
file, the owner rejects the operation and protects that mount if it is still
active. An external rename can cause this on Windows because the mount shares
delete access. Native write-back verification exercises ordinary paths.
[Path review scope](../../../.agents/references/review-decisions.md#rd-005-filesystem-links-and-path-redirection)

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

On native and browser, the host receives the snapshots independently of
picture delivery and GUI draws. At receipt it checks that the original drive
still holds the original disk under the same mount, and that the storage
binding still authorizes the target. An invalid target or mount is refused
and reported against the original drive and disk. For each valid
snapshot, it starts one asynchronous attempt as soon as the storage for that
binding is ready. Attempts for the same source run in closure order. The
host applies all accepted changes from one snapshot together. It checks the
original binding again before publication as the storage route permits.

For a packaged disk, the IndexedDB transaction commits or aborts the whole
image update. If acknowledgment is missing, the owner checks the attempt
identity and committed revision when storage can establish the outcome.
An unresolved result remains unknown.

A confirmed failure preserves the latest committed image. The mounted surface
can still supply the pulses written by the guest. The owner reports the
failure once with the original drive, disk, cause and known storage outcome.
Each later valid snapshot is a fresh attempt based on the complete track.
It can include earlier changes that are still present after a failed attempt. Loss of writable
access protects the affected mount if it is still active.
[Storage feedback](Application/GUI.md#packaged-browser-game)

A full internal machine snapshot holds raw tracks and their pulse phases and
gaps. Durable player progress instead uses the latest committed image at load.
The GUI host layer opens each requested current image and prepares tracks
for the saved video standard. The worker validates the complete set before
installation. It restores mechanics, clock domain, sampled
connector levels and queued deliveries without stepping
the machine or signaling an insertion. The native in-memory quicksave outside
a Library game also overlays samples already written during an open gate.
The next scheduled signal reaches the drive under current write protection.
[Save state restoration](Application/SaveState.md#player-progress)

[Paula](Paula.md#reconstructed-disk-engine-contract) owns data separation, the FIFO, synchronization and write serialization.

The [machine DMA tests](../../../crates/machine_loop/tests/test_floppy_media_dma.rs)
check successive DMA words, wrap at INDEX, the completion clock after a
mid-transfer restore, RAM contention and reset with prepared tracks. The
[ADF codec tests](../../../crates/floppy_image/tests/test_adf.rs) check the
encoded tracks and the [ADF recording tests](../../../crates/floppy_image/tests/test_adf_drive_recording.rs)
check which sectors a recording updates. The plan for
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
- [Disk-image codec](../../../crates/floppy_image/src/floppy_image.rs) selects the format, prepares magnetic tracks and merges recordings into image bytes. The format-specific code covers [ordinary ADF](../../../crates/floppy_image/src/adf.rs), [Extended ADF](../../../crates/floppy_image/src/extended_adf.rs) and [MFM sectors](../../../crates/floppy_image/src/mfm.rs).
- [Floppy implementation](../../../crates/floppy/src/floppy.rs): Drive state and integration behavior.
- [`floppy/pins.rs`](../../../crates/floppy/src/pins.rs): Serializable motherboard-facing signal state and its input boundary.

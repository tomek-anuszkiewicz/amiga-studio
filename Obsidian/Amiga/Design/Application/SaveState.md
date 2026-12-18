---
title: "Amiga 500 Save State Architecture & Serialization Specification"
aliases: ["SaveState", "State Serialization", "Snapshots"]
tags: ["amiga", "design", "savestate", "serialization", "snapshots"]
category: "Design"
subsystem: "general"
status: "active"
created: 2026-08-31
updated: 2026-12-18
related: ["[General Architecture.md](../General%20Architecture.md)", "[MemoryBus.md](../MemoryBus.md)", "[CPU Motorola M68000.md](../CPU%20Motorola%20M68000.md)", "[Machine Loop.md](../Machine%20Loop.md)", "[Agnus.md](../Agnus.md)", "[RTC.md](../RTC.md)"]
tracked_paths:
  - "crates/machine_loop/src/state.rs"
  - "crates/save_state"
---
# Amiga 500 Save State Architecture & Serialization Specification

> [!NOTE]
> The system's ownership and component isolation rules are defined in [AGENTS.md](../../../../AGENTS.md) and [General Architecture.md](../General%20Architecture.md).
> The master clock synchronization rules are described in [Machine Loop.md](../Machine%20Loop.md).
> [The memory bus specification](../MemoryBus.md) defines memory layout and low-memory overlay rules. The [machine loop](../Machine%20Loop.md) drives machine state serialization.
> The [Motorola 68000 CPU](../CPU%20Motorola%20M68000.md), [Agnus](../Agnus.md), [Denise](../Denise.md), [Paula](../Paula.md), [CIA](../CIA.md) and [RTC](../RTC.md) notes define their state schemas.

---

## 1. State ownership and persistence

The [machine's state code](../../../../crates/machine_loop/src/state.rs) captures and restores the data-only,
serializable `A500State` on native and WASM. It operates directly on machine
data, without file access, JSON encoding or PNG conversion. The machine and
the original subsystems retain ownership of chip values, CPU state, memory,
configuration, master CCK and motherboard deliveries. Restoration preserves
pending events without creating signal edges. The live CPU bank table is
rebuilt from the restored memory preset and boot overlay level. The save
stores those values and the memory contents.

The [`save_state` crate](../../../../crates/save_state) packages the machine snapshot and
its header for saving, converts them to and from JSON, and encodes preview
images as PNG. The dependency goes from `save_state` to `machine_loop`, which captures and
restores state on its own. The file and header types are `SaveState` and `SaveStateHeader`.

The worker invokes the `save_state` codec. The [frontend](GUI.md#input-and-output)
reads and writes the document as opaque data. Exchange passes the document
and the requested results between the host and the worker.

The JSON envelope has a `header` and a `state` object. The emulator worker
and debugger use the same file codec. The loader validates the required fields
and checks the state against its hardware configuration before restoring it.
A full internal machine snapshot keeps prepared tracks and the actual ROM bytes.
An in-memory quicksave retains the actual ROM bytes and saved drive state with
disk references. Player loads prepare tracks from the current sources. The
[internal migration contract](../../../../.agents/references/internal-migrations.md) governs changes to
the saved format.

For a disk read, the saved DMA count includes words already queued for RAM.
Subtracting the queued word count gives the number of input words the
[Paula disk engine](../Paula.md#reconstructed-disk-engine-contract) still needs to assemble. This identifies a block whose
input has ended while the last words await RAM service.

The saved CPU state retains the active execution sequence, the current
micro-step and its remaining clocks so execution can resume at the same
point. In builds with the Chip RAM DMA transfer check, the machine loop tracks
the grant and whether a word has transferred only during the current board CCK.
Each board CCK starts a fresh check, including the first one after restoration.

Pending keyboard releases survive a full type-ahead queue, preserving release
delivery through another capture and exact restoration.

The snapshot records attached drives, their mechanics, connector levels waiting
to be sampled and the machine reset generation. The [live session](GUI.md) owns
player activity bits, publication sequences and visible hold times. Restoration
starts their values at zero. The decoder accepts older files containing
Paula's former activity counters and recipient flags. New save documents omit
those members and the live machine's run and instruction tracking.

The snapshot excludes the live RTC and its independent battery offset. It
stores Denise's frame cursor with the [frame buffer](../Frame%20Buffer.md), preserving the write
position across visible and blanking boundaries. The buffer uses a fixed
720-sample row stride and the selected PAL/NTSC presentation profile. It also
keeps destination addresses for pending line output. PNG previews use exactly
the same 720 x 568 PAL or 720 x 480 NTSC rectangle as the host image.

Chipset engines stay in their owning crates. The only values for DMACON,
BPLCON0, DDFSTRT and DDFSTOP are in `state.agnus.dma`. The snapshot groups
sprite coordinates and vertical DMA latches under `state.agnus.sprite_dma`,
and restoration rebuilds the derived comparison results. Copper stores its
instruction progress and pending SKIP decision. A restored partial instruction
must wait for the next granted Copper DMA opportunity before consuming the
remaining word.

A failed load leaves the stored document and running machine intact.

## 2. Full snapshot contents

`A500State` includes the CPU's micro-execution state, physical memory and ROM,
Agnus, Denise, Paula, both CIAs, floppy, keyboard and game ports. The custom
chips already hold their own state values, so snapshots capture their
registers, input levels and pending changes directly without separate per-chip
wrappers.

Each receiver stores incoming inputs alongside the sampled levels and its own
synchronization state. The inputs include IRQ/TOD, disk control/data, game-port
drive and RGA events. CIA TOD/FLAG history and Paula interrupt levels stay
with their respective chips. The machine keeps one pending
`keyboard_reset_asserted` boolean, and the CPU keeps its IPL. Receivers own
pending delivery as state without a shared pending input frame or a parallel
connector model. A pending delivery has yet to change a register and is
distinct from the last four synchronization values.

To resume floppy status publication, the machine takes PA2–PA5 from CIA-A's
pending port A byte, or from its delivered byte when none is pending. If
the current drive levels differ, the motherboard captures them at the next
routing phase. The saved pending byte still arrives at its original input phase.

Resuming a snapshot at CCK T must produce the same subsequent state as
uninterrupted execution. This includes signals captured but awaiting delivery
and register words awaiting acceptance. The CPU preserves redirected sequences
and partial bus transfers using the saved [execution identity](../CPU%20Micro-Step%20State%20Machine.md#internal-registers-and-execution-state) and
transfer state, independently of the current instruction register.

Construction and reset establish released levels. Current snapshots require
all state fields and contain no host handles. There are no legacy defaults.
The saved configuration determines whether the [RTC](../RTC.md) is present. Its live clock
continues from current host UTC and its independently persisted offset.
Capture and restore omit its time, battery offset, calendar latches and controls.

---

## Player progress

Player save files carry the host creation time in UTC, a full-resolution PNG
preview, an optional description, and game and mounted-disk IDs when available.
The catalog asks the worker for the preview, timestamp, description and
associations. The codec reads these fields without decoding the machine state
or opening its sources. For a description edit, the codec returns the updated
document while preserving the creation time, preview, associations and raw
machine payload. An empty description removes the optional field. The native
host checks ownership before requesting the edit. Before replacing the file
under the catalog lock, it checks ownership again and verifies that the file
still contains the bytes supplied to the codec. The catalog can display
metadata and edit descriptions while source media are offline.

For **Load**, the host sends the original document, committed controls and
authorized source candidates. The worker validates the document once and
retains the decoded state while it requests missing sources. Replies carry
the request and source identities. A reply for an obsolete request or a
different source cannot install the machine.

Each ordinary save has a distinct identity even when several share a UTC
second. The native app stores ordinary progress in the game's directory.
The browser stores the complete save document and its catalog metadata in
IndexedDB under the game, profile and origin. Each keeps one quicksave and
one autosave as independent slots. The previous successful slot remains
available until its replacement commits. Legacy native save files remain in
place. The Library can load both slots and delete only ordinary entries.

Game captures an autosave after each ten seconds of active running time.
Elapsed Game time carries across suspensions and does not depend on emulation
speed. Paused time and visits to Library, Configuration or Studio do not count.
Closing creates no extra save. The machine owner captures the snapshot and
its full preview together without advancing time or releasing held input.
Native sessions outside a Library game retain their existing in-memory slot.
Starting a new non-Library session clears that slot.

Player loads restore the saved drive connections, disk assignments, disk-change
latches and mechanics at the saved CCK. A saved empty drive returns empty. The
worker requests each required disk by its saved identity and supplies the
saved video standard. The GUI host layer resolves the request among
authorized candidates, reads the current source and validates it through
`floppy_image`. The host replies with prepared tracks for the requested
standard. The worker matches each reply to the pending load and verifies
the complete set before installing it.
A full internal snapshot preserves the complete emulated surfaces, including
the phase of each magnetic pulse.

A Library save belongs to the game whose ID it records. The disk ID resolves
in that game's current manifest and names a file inside its disks directory.
Normal Library boot opens the current files for the manifest's startup
assignments. For a saved game, the worker verifies an available Kickstart by size and
SHA-256 or asks the host for the source with the saved digest. If the matching ROM is missing, **Supply Kickstart for restore**
in **Configurations** supplies a candidate for the current native session.

The browser resolves each disk ID returned by the worker against this game's
packaged disk and the base image identity stored with the progress. It uses the current committed image from IndexedDB or the
embedded image if storage confirms that no record exists. It checks the ROM,
game, media, hardware and current input settings before replacing the live
machine. State, preview, timestamp and catalog publish as one operation. Input
preferences, speed, host handles, image bytes, disk revisions, surface history
and pending writes stay outside player progress.

A file saves the requested **Read only** settings in `header.read_only`, in
order from DF0 through DF3. A browser load that finds a competing writer for
a readable, valid disk installs that drive protected and retains the saved
unchecked request. A read or validation failure rejects the entire load.

Before capturing a manual or quick save, the worker waits for the host to
acknowledge the outcome of outstanding disk updates on current mounts. For
each recorded change on a track with no open write, the worker also collects
the track and waits for the host's reply. Collection runs at the normal
boundary during Run, or during command processing when stopped. Changes on a
track with an open write stay pending, and capture leaves its gate active.
[Worker disk settlement](../../../../crates/exchange/src/worker/machine/disks/writes.rs)

For a load, the worker waits for outstanding recordings to settle before
the host reads the current committed sources. Settlement delays the dependent
command. While storage is pending, CCKs continue at the normal cadence when
running, and an independent **Pause** reaches its usual stop.
A guest write overlapping a load can commit after the host has prepared
the source for that disk. This includes a write that starts after the player
chooses **Quick load** while preparation is pending. The restored drive can
then use the image prepared before the overlapping write committed.

The host opens every source before the worker installs any of them. The restored
drives may include a given native physical file or packaged browser disk only
once, including read-only drives. A duplicate rejects the load. The worker
installs the validated machine and prepared drives together. The host keeps
the reservations for the accepted storage bindings.
Installation advances no CCK and creates no disk insertion edge. A rejected
load leaves the machine, run state and bindings intact. In the browser, a
successful explicit load uses the current run or manual pause intent. For an
ordinary native Library load, the Player records whether the player had
manually paused when they chose **Load**. A successful restore stays paused
if the player had manually paused and starts running otherwise. The selected
entry can be the current game or a different game. Opening **Library** pauses
for navigation and preserves manual pause intent. The save records the machine
state, and the load takes its pause intent from the Player. The worker applies
that intent when it installs the state and sends the final reply.
[Disk outcomes](../Floppy.md#durable-disk-images)

The native in-memory slot outside a Library game also retains samples already
written during an open recording. Quick Load installs those samples over the
current source. Unvisited samples keep their current value. Completed
recordings and updates still waiting on disk storage stay with the live session.

On the next CCK, saved DMA, serializer and connector state deliver the next
signal at the saved spindle phase. The controller observes the resumed
recording against the newly prepared source. The drive's current effective
write protection governs subsequent physical writes. If the
resumed write changes the track, the track becomes eligible when that write
ends. At field end or an earlier actual stop, the worker collects the latest
full track if no write is open on it. The host can apply it once to the
restored writable binding using the rules of the image format.
Ordinary ADF keeps validated sector payloads. Extended ADF can keep the raw
transitions when they fit the track's bit grid. A failed publication preserves
the latest committed image. [Recording rules](../Floppy.md#spindle-heads-and-magnetic-recording)

A file load uses the complete image prepared from the current source and
continues its saved transfer normally. File saves and full internal snapshots
exclude recording observations.

Each native library game owns a collection of named start states outside its
`saves/` directory. Each manifest entry has a stable file identity and a
player-visible name. To add one, the frontend confirms the selected ordinary
save or current quicksave belongs to the collection it can copy from. It copies
the stored bytes unchanged into the game's collection before publishing the
entry. The frontend lists these entries using the manifest, file availability
and catalog metadata. Ordinary saves and quicksave replacement leave these
copies intact. Rename changes only the display name.
Delete affects only the chosen entry and its owned file after the Undo period.
Closing the app within that period cancels the deletion and keeps the entry
and its file. The browser package includes the unchanged bytes of the named
files selected in the manifest. The author tests those files before packaging.
Ordinary native progress and the two native slots stay local.

Named start states load only when selected explicitly. They use the same
restore and play behavior as an ordinary save file. The frontend reports a
missing matching Kickstart when the player requests a load. The host opens
the current disk sources and prepares their tracks. The worker validates the
saved state, game and media association, prepared tracks and committed input
settings before installing the saved machine and drives. A successful restore
uses the captured hardware.
**Start game** and Game Reset boot with the configured startup assignments.

After restoration, the frontend releases held controls, queues key releases
for delivery through the normal Amiga keyboard protocol and discards host input
queued before the load. The save records which type of device was attached to each
game port. The frontend uses the current host mappings and compares the device
type saved for each port with the type selected in the session's current
settings. If the types differ, it installs a new device with no controls held,
or disconnects the port if the settings call for it. If the types match, the
saved device keeps its emulated phase, such as a mouse's position in its
quadrature pulse sequence. The chips receiving those signals keep their saved
state and continue sampling at their original phases. Start states, ordinary
saves, quicksaves and autosaves share this policy.

## 3. Differential Save States (`A500DiffState`)

Differential full-machine rewind remains a design proposal. The proposed
format and remaining work are listed under [debugger work](../../../../ROADMAP.md#debugger-execution-control).

---

## 4. File loading and restoration

The file codec stores the preview PNG, each populated RAM bank and the full
Denise frame storage as individual strings in standard padded Base64. Optional
RAM banks use explicit nulls. The frame stores ARGB pixels as little-endian
32-bit words in row order, including the backing rows outside the visible
NTSC image. The reader checks bank lengths and presence against the saved
hardware and verifies the frame geometry. The preview remains an opaque PNG
payload for the frontend.

The ROM reference stores a lowercase SHA-256 digest (`sha256`), an optional
display name (`name`), and a `synthetic` flag. The codec checks the 262,144-byte source against the digest. The debugger can regenerate its
built-in ROM from deterministic boot vectors and verify the result.
Saving a machine with a patched ROM requires a source matching its current bytes.

An inserted drive stores a reference object in `track_data` with a single
`locator` property. The locator is null for anonymous media supplied by drive.
An empty or disconnected drive stores null in `track_data`. For capture,
the GUI host layer confirms the bound source is available and the image
passes codec validation. The save-state code uses the source identity and
validates the mounted drive's track count. For restore, the worker uses the
locator and assigned disk identity to request the current source. The GUI
host layer returns validated [prepared tracks](../Floppy.md) for the video
standard stored in the save.

The worker validates the selected state, prepared media and committed
controls before replacing the live machine and publishing the updated input
generation. Restoration adopts the saved configuration, RAM, ROM, CPU
micro-execution state, chip values, pending deliveries and drive mechanics.
It resumes from the saved CCK without a boot or an insertion pulse. A
missing, unreadable or malformed required ADF leaves the current session
intact. Data already transferred to guest memory remains in the saved state.

## 5. References

- [vAmiga Snapshot Component Implementation](../../../../ref_src/vAmiga/Core/Media/Snapshot.cpp): Snapshot serializer for Amiga hardware state, block headers, and uncompressed RAM payloads.
- [CPU State Snapshot Implementation Source](../../../../crates/cpu/src/state.rs): Living Rust `CpuState` data structures implementing Serde serialization and deserialization.

- [Pure state](../../../../crates/machine_loop/src/state.rs): Defines the core snapshot schema.
- [Headless session persistence](../../../../crates/debugger/src/session/state.rs)
- [Save document](../../../../crates/save_state/src/document/mod.rs) defines the file envelope, JSON and PNG persistence.
- [Restore](../../../../crates/save_state/src/document/restore.rs) rebuilds machine state from a saved document or in-memory progress and the supplied images.
- [Machine preparation](../../../../crates/save_state/src/machine/mod.rs) prepares the ROM, ports and disks for ordinary startup. Its mounting code also serves Reset and individual disk changes.

---
title: "Amiga 500 Save State Architecture & Serialization Specification"
aliases: ["SaveState", "State Serialization", "Snapshots"]
tags: ["amiga", "design", "savestate", "serialization", "snapshots"]
category: "Design"
subsystem: "general"
status: "active"
created: 2026-08-31
updated: 2026-12-05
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
pending events without creating signal edges.

The [`save_state` crate](../../../../crates/save_state) packages the machine snapshot and
its header for saving, converts them to and from JSON, and encodes preview
images as PNG. The dependency goes from `save_state` to `machine_loop`, which captures and
restores state on its own. The file and header types are `SaveState` and `SaveStateHeader`.

The machine owner encodes or decodes JSON. The [frontend](GUI.md#input-and-output) reads and writes
the resulting documents.

The JSON envelope has a `header` and a `state` object. Frontends and the
debugger use the same file codec. The loader validates the required fields
and checks the state against its hardware configuration before restoring it.
A full internal machine snapshot keeps prepared tracks and the actual ROM bytes.
The Manual quicksave retains the actual ROM bytes and saved drive state with
disk references. Player loads prepare tracks from the current sources. The
[internal migration contract](../../../../.agents/references/internal-migrations.md) governs changes to
the saved format.

For a disk read, the saved DMA count includes words already queued for RAM.
Subtracting the queued word count gives the number of input words the
[Paula disk engine](../Paula.md#reconstructed-disk-engine-contract) still needs to assemble. This identifies a block whose
input has ended while the last words await RAM service.

The state uses access timestamps in place of CPU admission countdowns
and shared Chip RAM transfer descriptions. It retains the active CPU sequence
identity, CPU bus-cycle start, operation the bus refused and the CPU must retry,
and last shared Chip RAM access. Cloning or restoring preserves an occupied
cycle without creating another transfer opportunity. Pending keyboard releases
survive a full type-ahead queue, preserving release delivery through another
capture and exact restoration.

The snapshot records attached drives, their mechanics, connector levels waiting
to be sampled and the machine reset generation. The [live session](GUI.md) owns
player activity bits, publication sequences and visible hold times. Restoration
starts their values at zero. The decoder accepts older files containing
Paula's former activity counters and recipient flags. Current exports omit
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

Files that fail validation remain on the host. A failed load leaves the running
machine intact.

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
The catalog checks the complete document and supports previews and description
edits while source media are offline. Editing a description preserves the
creation time, preview, associations and machine snapshot.

A desktop library game designates one save as its quicksave. Each Quick save
writes a new file before replacing the designation. The previous file remains
ordinary progress. On first opening legacy data, the app can designate the
existing save referenced by legacy slot 1. An empty recorded designation keeps
it cleared across restarts. Manual sessions on both hosts retain one in-memory
quicksave and can import compatible files. The desktop can export a save file
from Game or Developer Studio. Browser Manual Game retains file export until
the browser save changes in [roadmap item 7.3](../../../../ROADMAP.md#task-7-3).

A Manual Quick save replaces a single in-memory slot. A new Manual launch
clears the slot. The running session selects which Quick save and Quick load
actions apply. The Manual slot retains the ROM and its source for later export.

Player loads restore the saved drive connections, disk assignments, disk-change
latches and mechanics at the saved CCK. A saved empty drive returns empty. The
frontend opens each saved source and uses its current bytes to prepare the
tracks. An ordinary ADF supplies sector payloads. An Extended ADF can also
supply raw tracks, including sync patterns, gaps and their declared lengths.
A full internal snapshot preserves the complete emulated surfaces, including
the phase of each magnetic pulse.

A native Manual load opens its recorded path among the disk sources available
to the frontend. A library disk ID resolves in the saved game's current
manifest and points into its disks directory. Normal library boot opens the
current files for the manifest's startup assignments. For a file restore the
frontend verifies the Kickstart by size and SHA-256.

On a fresh browser page, add the matching Kickstart in **Configurations**
and select disks in **Manual setup**. Choose **Return to session**, then
**Import state**. The frontend resolves a recorded filename using current
selections and their assignments. A picker handle supplies the current file
when access allows it. A byte-only selection supports reads. Missing or
unresolved ambiguous sources prevent the load.

A file saves the requested **Read only** settings in `header.read_only`, in
drive order from DF0 through DF3. A Manual slot also saves those settings.
Loading progress applies them before guest execution. Starting a new game with its configured initial
state checks all four boxes. An unchecked drive with a readable source and
no writable binding keeps its checkbox clear and reports effective protection.
Paths and locators grant no file access on their own. Host handles, permissions
and writes still waiting to reach disk image files stay with the frontend.

Before replacing the drives, the frontend closes their open recordings and
finishes writing recordings to the files bound to the current session. A load can
continue once those updates finish. If an update fails, the load stops and the
frontend keeps the current machine, the file binding and the update it could
not write. The player
can retry the update or discard it and keep the last valid ADF. Installing
prepared drives advances no CCK, creates no connector edge and leaves their
files intact.

A Manual slot also retains the samples already written during each open
recording, including erased pulses, equal-valued writes and samples on both
sides of INDEX. A gate still awaiting delivery has written nothing. Quick
load installs these samples at their original positions on the current
source. Every unvisited sample keeps its current value. The slot carries
neither completed recordings nor updates still waiting to reach disk image files.

On the next CCK, saved DMA, serializer and connector state deliver the next
signal at the saved spindle phase. The controller observes the resumed
recording against the newly prepared source. The drive's current effective
write protection governs subsequent physical writes. When the write gate
closes, the frontend can apply the resumed recording once to the restored
writable file. An ordinary ADF can keep changed, validated sector payloads.
An Extended ADF can keep raw transitions from the recorded interval when they
fit the track's bit grid. If the update cannot be saved, the frontend keeps the
current file for retry or discard. [Recording rules](../Floppy.md#spindle-heads-and-magnetic-recording)
A file load starts with the complete current source and continues its saved
transfer normally. File saves and full internal snapshots exclude recording
observations.

Each native library game owns a collection of named start states outside its
`saves/` directory. Each manifest entry has a stable file identity and a
player-visible name. To add one, the frontend validates the selected stored
save or current quicksave and copies its unchanged snapshot bytes into the
game's collection before publishing the entry. Ordinary saves and quicksave
replacement leave these copies intact. Rename changes only the display name.
Delete affects only the chosen entry and its owned file after the Undo period.
Closing the app within that period cancels the deletion and keeps the entry
and its file. The game's legacy initial-state reference and asset remain
independent.

Named start states load only when selected explicitly. They use the same
restore and play behavior as an ordinary save file. The frontend reports a
missing matching Kickstart when the player requests a load. It prepares the
disks in their saved drives from the current sources. It validates the saved
state, game and media association, and committed input settings before
replacing a live session. A successful restore resumes the
saved machine with its captured hardware. A game with a legacy initial-state
reference can still launch it or use explicit normal boot.

After restoration, the frontend releases held controls, queues key releases
for delivery through the normal Amiga keyboard protocol and discards host input
queued before the load. The save records which type of device was attached to each
game port. The frontend uses the current host mappings and compares the device
type saved for each port with the type selected in the session's current
settings. If the types differ, it installs a new device with no controls held,
or disconnects the port if the settings call for it. If the types match, the
saved device keeps its emulated phase, such as a mouse's position in its
quadrature pulse sequence. The chips receiving those signals keep their saved
state and continue sampling at their original phases. Initial states, library
saves, imported files and quicksaves share this policy.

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
display name (`name`), and a `synthetic` flag. The frontend checks the
262,144-byte source against the digest. The debugger can regenerate its
built-in ROM from deterministic boot vectors and verify the result.
Exporting a patched ROM requires a source matching its current bytes.

An inserted drive stores a reference object in `track_data` with a single
`locator` property. The locator is null for anonymous media supplied by drive.
An empty or disconnected drive stores null in `track_data`. Capture checks
source availability, the ADF layout and the mounted drive's track count.
The frontend uses the locator to resolve the current source, then requests
[prepared tracks](../Floppy.md) from the disk-image adapter. The adapter recognizes
an Extended ADF signature before checking the ordinary 901,120-byte ADF size.
It rejects malformed or unsupported images before the frontend installs the
prepared medium.

The frontend validates the selected state, required images and committed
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
- [Save format](../../../../crates/save_state/src/save_state.rs): Implements the file envelope, JSON and PNG persistence.

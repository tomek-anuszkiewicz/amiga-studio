---
title: "Amiga 500 Configuration Specification (A500Config)"
aliases: ["A500Config", "Configuration", "Machine Configuration"]
tags: ["amiga", "design", "config", "presets"]
category: "Design"
subsystem: "config"
status: "active"
created: 2026-09-05
updated: 2026-12-18
related: ["[General Architecture.md](General%20Architecture.md)", "[Physical Memory.md](Physical%20Memory.md)", "[MemoryBus.md](MemoryBus.md)", "[RTC.md](RTC.md)", "[Machine Loop.md](Machine%20Loop.md)"]
tracked_paths:
  - "crates/config"
---
# Amiga 500 Configuration Specification (`A500Config`)

> [!NOTE]
> The host supplies ROM and disk images as byte slices (`&[u8]`) and passes an
> `A500Config` when it creates the machine. The selected hardware preset defines
> the memory layout. The core leaves filesystem access to the host, so the same
> interface works in the native app and in WebAssembly. See [AGENTS.md](../../../AGENTS.md).
> The [`crates/config`](../../../crates/config) crate implements configuration.
> The components apply the configuration to [physical memory](Physical%20Memory.md), [motherboard routing](MemoryBus.md), the [RTC](RTC.md), the [Agnus](Agnus.md) and [Denise](Denise.md) models, and [machine setup](Machine%20Loop.md).

All presets use the same CIA banks `$A0-$BF` and custom banks `$DE-$DF`.
The physical memory code and the production router both import the same
[address bounds](../../../crates/config/src/address_map.rs) to classify
addresses. These constants define address ranges only. During a transaction,
[MachineBus](MemoryBus.md#cia-and-boot-overlay) selects the register and decides
whether to accept the access.

Configuration provides hardware presets, register definitions, the shared
mutation queue and `big_array` Serde support. The array helper sits below the
subsystem crates and works independently of the high-level [save format](Application/SaveState.md).
The `hpos`/`vpos` counters and field/line state that track the beam belong to
[Agnus](Agnus.md#motherboard-transport-boundary).

---

## 1. Focused Scope: 3 Canonical Hardware Presets

The core supports exactly **three canonical hardware presets**. Limiting the
set of hardware combinations supports the goal of cycle-exact emulation.

| Preset | Installed memory | RTC |
| --- | --- | --- |
| `Bare512k` | 512 KB Chip RAM | None; open bus at `$DC0000` |
| `Standard1Mb` (default) | 512 KB Chip + 512 KB Slow RAM at `$C00000` | OKI MSM6242B at `$DC0000` |
| `ExpandedPowerUser` | 512 KB Chip + 512 KB Slow + 4 MB Auto-Config Fast RAM at `$200000` | OKI MSM6242B at `$DC0000` |

The standard PAL profiles use Agnus 8371 and Denise 8362, with a mouse on
port 1 and a joystick on port 2. Kickstart 1.2/1.3 is supplied externally.

---

## 2. Configuration Immutability & Data Structure

To keep memory and device settings within the three supported profiles,
[`A500Config`](../../../crates/config/src/config.rs) allows changes to those
settings only by switching the entire preset atomically. Changes to internal
configurations follow the
[internal migration contract](../../../.agents/references/internal-migrations.md).

---

## 3. ROM & Image Injection Interfaces

The emulator core is independent of the host system and its filesystem. The
host must supply ROMs and disk images as external byte slices (`&[u8]`).

- **Kickstart ROM Injection** accepts exactly 256 KiB (262144 bytes) in every preset, matching the factory Kickstart 1.2/1.3 configuration. When installing the image into a live machine, `MachineBus::write_storage_bytes_debug()` checks the length before writing it. The debugger and GUI pass along the error for an invalid length. Larger upgraded ROMs are outside the supported configuration.
- **Floppy ADF Injection** supplies raw byte slices `&[u8]` to the disk drives. The same interface works in native environments and WebAssembly canvas contexts.
- **Zero Host I/O in Core** keeps `std::fs` operations outside the core emulation engine.

---

## Named frontend configurations

The frontend combines one of the three presets with a ROM selection, four drive
connection choices and two independent game-port devices. The user chooses
peripheral attachments separately from memory and chipset. Each named
configuration has a stable ID, an editable name and references to reusable
keyboard and controller mappings. Renaming the configuration preserves its game
associations. Configurations have no per-game inheritance or hardware overrides.

In the native app, each library's root contains its catalog of named configurations
and mappings. A library configuration keeps the path of its selected Kickstart
relative to that root. A library copy carries its profiles and firmware with it.
The current user's application storage holds the selected root,
active editor selection and other host preferences. An accessible library
without a catalog starts with the built-in profile and keyboard joystick
presets. If the native app cannot read or validate an existing catalog, it reports
the problem and protects its contents. On first upgrade, the native app transfers
the previous native catalog into its previously selected library and preserves
all IDs. It
keeps an exact backup of the old settings and reports any conflict or
unavailable Kickstart that prevents the transfer.

**Add Kickstart** copies the selected file into `kickstarts/` under its
original filename and extension. Both an existing destination and a recorded
path reserve the name. A collision leaves the library and picker history
intact and asks the player to rename the source and retry. The library's
`kickstarts.json` records the relative path, release recognition, support
status and SHA-256 of the imported bytes. The native app makes the new firmware available to select and remembers the source
directory after saving both the file and its record.
If either save fails, it preserves the preceding inventory and releases the
new name for retry.

When opening the library, the native app adopts the existing
`_shared/kickstart-1.3.rom` if saved profiles reference it. It leaves the source
in place, verifies the managed copy byte for byte and updates all matching
references in one catalog write. Profile IDs and game assignments are retained.
If a copy already exists after an interrupted transfer, identical bytes allow
the profile update to proceed. An unavailable or invalid source, different
destination bytes or a failed catalog write leaves the old references intact
and produces a diagnostic. Other existing ROM references retain their paths.
Adoption and opening a library leave unregistered files outside the inventory.
An existing saved profile with an unregistered ROM can boot from its retained
reference using the complete image size check.

The host accepts only complete 262144-byte Kickstart files. Recognition uses the
full image's size and SHA-1 digest. The recognized record is **Kickstart 1.3 rev
34.5 (A500/A1000/A2000)**, part `315093-02`, SHA-1
`891e9a547772fe0c6c19b610baf8bc4ea7fcb785` and reference CRC32 `c4f0f55f`.
Recognition identifies an official release. To claim support for an operation,
the project must confirm that it works with the exact image. Other images of
the required size remain selectable as custom firmware. The image with SHA-256
`ee05862d8102a08436ac4056da7d549db31625c7d47b24dfb7b3c9a5c113ca53` has
recorded PAL A500 OCS boots with the original cross1 ADF. The support label
applies to that boot operation. [WinUAE ROM database](https://github.com/tonioni/WinUAE/blob/ee784914c8d61bb503d137e358b22fcc4758a294/rommgr.cpp#L151) · [Recorded boots](../../../DIARY.md#16-native-kickstart-and-disk-program-execution)

The browser build resolves one native Library configuration and compiles its
hardware, firmware, port types and input settings. Game-specific input edits
in the browser cover mouse sensitivity, emulator and controller shortcuts,
Amiga keyboard remapping and the configured joystick's source and mappings.
A disconnected gamepad leaves the selected source available for manual change.
**Save** applies the edit and stores it in IndexedDB for the same game, origin
and profile. **Cancel** preserves the previous settings. The browser editor
keeps the packaged hardware and port types and uses existing mapping entries.
Loading progress keeps the committed input settings.

The user edits configurations in the [GUI](Application/GUI.md), which also
validates their launch choices. The saved machine hardware, ROM and drive
progress govern restoration. Launch choices are independent of game-port
attachments and host input settings. The GUI applies edits to launch choices
only on an explicit launch. The user can still continue the existing machine.
The active session keeps its library and named configuration identity when the
user selects another profile or library for a future launch. When loading into
that session, the player uses its committed controls and mappings to determine
port attachments and host input, even if the captured device types differ.
The native app exposes the controller action **Open developer view** and uses it
to switch between Game and Studio. The browser Player exposes only the
shortcuts that apply to Game and its available views.
Host paths, controller identities, mappings and presentation preferences stay
outside the machine snapshot.

## 5. Deferred Peripheral Extension

The roadmap tracks the [remaining work on extended peripherals](../../../ROADMAP.md#deferred-bus-and-peripherals).

---

## Shared propagation state

The shared [MutationQueue](../../../crates/config/src/mutation.rs) preserves
issue order. Pipeline writes can share the queue. OverwritePending replaces
only a pending write with the same destination and mode. The queue puts the
replacement after the retained writes. It refuses zero-delay writes. If an
insertion would overflow, the owner stops before changing writes still in the
queue or selected for this tick. The new write stays unapplied. An entry can
be replaced even at full capacity. The overflow report includes capacity,
occupancy, register, value, requested delay, mode and the source location of
the failure.
CIA captures writes at its own falling-E boundary. Custom-register delays and
routing belong to [MachineBus](MemoryBus.md#custom-registers-and-specialized-chips).

At each tick the queue selects all due writes before the chip applies any of
them. Any writes staged while the chip applies them must wait for a later
tick. Snapshots save pending writes only. Reset cancels pending writes and
the observation of an already committed write. The loader rejects stored
state with too many entries or a write with zero remaining delay. Restoration
and cloning must avoid delivering committed observations again.

## 6. References

- The address boundaries for 512 KB Chip, 512 KB Slow and the 8 MB Auto-Config address space are documented in the [Amiga Hardware Reference Manual: Appendix D (System Memory Map)](../Reference/Hardware%20Reference%20Manual/12%20-%20Appendix%20D%20-%20System%20Memory%20Map.md).
- Motherboard revision differences, video timing selection and expansion bus options are described in the [A500/A2000 Technical Reference Manual: Section 1 (Summary of Differences)](../Reference/A500%20A2000%20Technical%20Reference%20Manual/01%20-%20Section%201%20Summary%20of%20Differences.md).
- The [configuration source](../../../crates/config/src/config.rs) implements `A500Config`, the hardware presets `Bare512k`, `Standard1Mb` and `ExpandedPowerUser`, and the video standards.
- Custom chips and CIAs use the [mutation queue](../../../crates/config/src/mutation.rs) for fixed storage, issue ordering, observations of due writes, and serialization of pending writes.

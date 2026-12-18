---
title: "Amiga 500 GUI"
aliases: ["Frontend Architecture", "Developer Studio GUI", "Amiga 500 Developer GUI Specification"]
tags: ["amiga", "design", "gui", "egui", "eframe"]
category: "Design"
subsystem: "gui"
status: "active"
created: 2026-09-05
updated: 2026-12-18
related: ["[egui best practices](../../../../.agents/references/egui-best-practices.md)", "[Debugger.md](Debugger.md)", "[General Architecture.md](../General%20Architecture.md)", "[Keyboard.md](../Keyboard.md)", "[Mouse.md](../Mouse.md)", "[Audio.md](../Audio.md)", "[Denise.md](../Denise.md)", "[RTC.md](../RTC.md)"]
tracked_paths:
  - "crates/gui"
  - "crates/exchange"
  - "tests/fps/runners/gui"
  - "tests/fps/floppy_fps/window.rs"
  - "tests/fps/mixed_load_fps/window.rs"
---
# Amiga 500 GUI

The GUI presents the Amiga display and debugger state and translates actions
on the host into machine input. Playback of the machine's audio is planned.
The emulation core owns machine behavior and runs independently of the window
or browser.

Both builds share the Game view and its emulation path. Every browser GUI
build runs the Player with one packaged Library game. The native application
offers Game and Developer Studio on the same live machine.

- **Game view** presents the framed Amiga screen and player controls. The
  toolbar opens **Library** on both hosts.
  It also shows machine status, speed, measured FPS, theme, interface zoom,
  image scale and mouse capture help. The controls share one row when space
  permits and wrap as needed. Inspection panels and debugger shortcuts are
  inactive.
- In the native app, **Developer Studio** places the screen in a workspace with
  execution controls and state inspection. The debugger specification defines
  the behavior behind those controls. [Debugger specification](Debugger.md)

The native app opens the game library at startup. To set up the first game,
open **Configurations** and use **Choose library directory...** under
Application settings, then click **Save**. Cancel in the directory picker or
the editor preserves the committed directory. A new writable library supplies
the **Standard A500** configuration. Library operations require an accessible
selected directory. If the directory is unavailable, the native app directs the player
to Configurations. By default, the app stores the chosen root, last-used
picker directories, recent Kickstart import paths and presentation preferences
in the current user's native application storage. Launch
`amiga-studio --profile-dir <directory>` to read and write settings in that
directory's `app.ron`. Select the Library through **Configurations** as usual.
The browser loads the packaged game's
[configuration](../Configuration.md#named-frontend-configurations) and committed input preferences.

A game references one configuration in its library and owns its ordered disks,
description, artwork, named start states and player saves. If a start or load
requires a configuration and the reference is absent or unresolved, the app
reports the error and keeps the manifest and live session intact. In **Library**,
edit the game, select an existing configuration and save the edit. If the
library has no configurations, first create one in **Configurations**. Saving
the game reference is independent of launch. Choose **Start game** or **Load**
again when ready.

Before deleting a configuration, the app lists the games that use it and asks
the player to confirm. When there are references, the player must select another
existing configuration. The app checks the affected games' media and startup
drives, saves and verifies their replacement references, then removes the old
configuration. If discovery, validation or a write fails, the app keeps the old
configuration, reports any references it already saved and reloads the library.

The Library offers Add game when the selected directory is writable and has a
configuration. Cancel or Discard in Configurations keeps the previous directory.

The Library filters the displayed names by case-insensitive substring as the
player types. Clearing the field restores the original sorted list. If the
filter hides the selected game, the player's selection is retained and its
actions are hidden. Typing belongs to the host text editor.

The native app subscribes to filesystem notifications for the committed
library directory and its subdirectories. Changes from this application and
external tools trigger the same automatic refresh. The GUI groups bursts of
notifications and discovers published entries in the background, including
while the machine is paused. A backend report of missed notifications triggers
a new scan. If the app cannot watch or read the directory, the Library
reports that status and points to Configurations.

Refresh retains existing game selections by ID within the same library and
preserves the filter and unsaved drafts. Changes to the library's configurations
and mappings affect future launches. External edits leave the live machine and
its committed controls unchanged. Conflicting edits fail at Save. Saving a
different library directory switches the watcher and discards old-library
notifications and scan results. The current session keeps its original save
and media ownership. The native app releases the watcher at shutdown.

The configuration editor opens on its own screen and keeps a separate draft
of the complete catalog, including profile creation, selection and reusable
mappings. Switching profiles in that screen keeps all draft edits. When the
user selects Save, the editor first validates the changes. While the machine
is paused, the component that runs it applies the controls for the active
session. The editor then makes the saved settings visible. If Save fails, the draft stays
available and the committed catalog keeps its previous settings. Cancel
discards the draft, including invalid edits, and returns to the screen that
opened the editor. Leaving with unsaved edits offers Save, Discard and Keep
editing. With no unsaved edits, navigation proceeds directly. The editor asks
the player to finish or discard profile edits before switching libraries.
The native catalog is written through the editor and explicit catalog actions.

Saving controls updates the active session's named configuration without a
restart when the editor is working in that session's library and the profile
still exists there. Selecting another profile or library affects future
launches. The live machine retains the original library, saves, media and
committed controls, including after deletion or reassignment of its profile.
The machine remains paused until resumed. RAM, ROM, video and drive choices
take effect only when the player launches a machine.

When port devices change, the machine installs neutral devices only at the
changed endpoints. Unchanged mice keep their quadrature phase. Before execution
resumes, old input is released and invalidated while chip-side JOY/POT and CIA
state are preserved. Every user load, including a Library load or **Quick load**,
uses the same policy for releasing controls and attaching devices.
Capturing a save reads machine state and leaves the current controls and queued
input in place.

The native library provides Add game and Edit game forms. The user enters a
name, an optional description and a named configuration. The disk picker
accepts several ADF, ZIP and 7z files in one selection. Additional selections
append to the draft. The native app remembers the last confirmed disk picker
directory across restarts, independently of the library and ROM locations.
Cancel keeps that directory. If it is unavailable, the picker uses an existing
parent or the system default.

The host reads regular ADF members of archives and keeps their basenames.
The disk-image adapter checks each image for the UAE-1ADF signature and
validates its single-revolution DD track table or the standard 880 KiB sector
layout. The host reports unusable inputs and keeps valid disks in the draft.
If a disk already in the draft or saved with the game contains identical image
bytes, the host treats that image as already added. If different images would
use the same destination filename, the player chooses which file to keep.
Save copies each accepted ADF to `<game>/disks/<filename>`. Each entry in the
ordered `disks` array has an `id`, a `filename` and an optional boolean
`allow_writing`. The filename is a single ADF basename and supplies the
displayed name. Startup and save associations use stable disk IDs.
`allow_writing` records the editor's **Allow writing on insertion** setting.
When omitted, it defaults to `false` and the disk starts read-only.

**Startup disks** lets the user choose a saved game disk, a disk in the draft
or Empty for each drive from DF0 through DF3. All four choices start empty
for a new game.
Importing disks leaves those choices as set by the user. Save records the new
disk IDs for any drives assigned to disks in the draft.
Assign each disk to at most one drive connected in the chosen configuration.
[Disk mount requirements](../Floppy.md#durable-disk-images)

The game's name is also its folder name. Saving a new **Add game** entry
assigns it a persistent random game ID. Renaming preserves game and disk IDs,
saves, initial states and other files. The library rejects invalid names and existing
destination folders without overwriting another game. Cancel leaves the files
as they were. Editing a running game's startup assignments leaves its current
media in place.

The native library uses the declared artwork path when present. With no
declared path, it checks `cover.jpg`, `cover.jpeg` and `cover.png` in that order.
The first existing file determines the cover. Each Library tile reserves a
square above its selectable title, up to 110 points per side and limited by the
available width. Artwork fits inside the square at its original proportions.
If the selected cover is missing or unreadable, the square shows a blank frame
with the current theme's outline. The game remains playable. File notifications
refresh covers after changes on disk.

In Add game or Edit game, choose a JPEG or PNG file or paste an image with
Ctrl+V (Command+V on macOS). The editor previews the image at its original
proportions. A focused text field keeps its ordinary text paste. Image paste
belongs to the editor and does not reach the emulated machine. A rejected image
leaves the current draft preview intact and the editor reports why. Save game
stores and selects a copy in the game directory. When a save replaces an
existing game's cover, the first Library view after Save game shows the new
image immediately, independently of the background rescan. Cancel discards the
image with the draft. The saved image remains available after the source file
or clipboard contents change.

In the native **Library**, add an ADF or an ADF from a ZIP or 7z archive,
assign it to a startup drive and choose whether fresh mounts allow writes.
**Start game** boots from the game's configuration and startup assignments.
The app publishes the new title and disks after the machine owner confirms
successful installation. [Floppy media](../Floppy.md#durable-disk-images)

### Packaged browser game

The author passes the native game directory to the browser build. The package
keeps that entry's game ID so a rebuild can find its previous local progress
in the same browser profile and origin. Changes to Kickstart, hardware
configuration or packaged disks can affect whether a saved session can be
restored. To give a release separate progress, create a new **Add game** entry
and build its package. This also separates progress when the new package is
served at the same URL.

The builder validates the game manifest, selected configuration, Kickstart,
disk assets and startup assignments. It reads the designated named start-state
files and includes their bytes unchanged. The author tests these states before
packaging. The builder adds the ordered disk list, startup assignments,
controls, title, description, cover and designated states to a custom section
of the compiled Player's Wasm module. The Player reads that section at startup.
Omit the directory to package the
interactive demo from the project's example Library. Its synthetic startup ROM
reads DF0 and draws the board from the sector bytes. The direction keys move a
sprite and Space fires.

Opening the game reads its local progress. If there are named start states or
saved progress, the Player shows **Game & saves** with the game's title and
waits for a choice.
Otherwise it boots the configured startup drives, including empty drives.
A gesture to enable input or audio continues the same boot. A successful
explicit load or reset opens Game. The browser offers no native authoring or
file transfer. The disk selectors contain only the supplied disks.

In the browser, **Game & saves** in Game View opens the packaged game's
prepared starts and saved progress. The session navigation offers
**Game & saves** and **Controls**, and the input editor is headed **Controls**.
The native app uses **Library** and **Configurations** for setup navigation.
On either host, opening the game list or input editor from Game pauses the
machine and releases capture. **Return to session** opens the same
paused machine. To continue, choose **Resume**. Explicit load restores the
machine and starts execution unless the player had paused it manually.
**Reset** prepares the startup assignments and starts execution even after a
manual pause. Browsing a choice or preview leaves the current machine intact.

A browser tab starts at normal speed. The player can change it during play.
Reset, media changes, saving, loading and opening Controls keep that tab's speed.
Leaving fullscreen releases mouse capture. Moving the Player to the background
releases held keyboard keys and mouse buttons and preserves its run or pause
state.

When multiple tabs in the same browser profile and origin open the same game,
each shows a warning and suspends the machine. The page queues its overlap
state through Exchange independently of drawing. The worker applies known
overlap before the first guest execution and can suspend during a pending
storage operation or picture request. If the command queue is full, the page
retries its latest state when space becomes available. Once one tab remains,
it returns to its own prior view and run state. A manually paused tab stays
paused. The same browser profile and origin recover the last committed
progress, disk revisions and input preferences after close.
Closing the page or app requests no additional progress save.

The player panel aligns the DF0 through DF3 labels, drive status and disk
selectors. Connected drives share the available selector width. Hover over a
selector to read its full filename. Disconnected drives show their status in
the same column. The panel offers the session's **Pause** or **Resume** action,
Reset and save/load. Pause or Resume stays unavailable
while the current machine operation finishes. Drag the vertical divider to
resize the side panel.
The frontend remembers its width in host UI storage and bounds it to the
available space. Narrow windows put the same controls in a collapsible panel
below the display. The image keeps the aspect ratio of the complete
framebuffer.

After the machine owner confirms a library launch or restore, the main caption
shows the full title recorded in the game's manifest. Saving a rename of that
entry updates the caption. Browsing and edits to other entries preserve the
active title. If a launch is underway, canceled or fails, the current title
stays on screen. The native window caption is **Amiga 500 Developer Studio** when
no Library game is active. The browser document title is **Amiga 500 Player**.

**Reset** in the player panel cold-resets the current machine and starts
execution, including when the player paused before clicking it. For a library
game, the owner first restores the active game's startup assignments, including
empty drives. It prepares the complete set before changing any drive. The
current hardware configuration stays in effect and each assigned drive must
already be connected. A failure preserves the current media and execution
state and reports the cause. A machine outside a Library game keeps its
inserted media.

In the library, **Start game** opens Game and runs the machine with the game's
saved startup assignments. When the saved configuration has no Kickstart for
a normal boot, the app names that configuration. Open **Configurations**,
use **Add Kickstart** if needed, select the Kickstart for that configuration
and save. Return to the game and retry **Start game**. Named start states load
only when the player chooses them. If all four startup assignments are empty,
normal boot and player Reset leave all drives empty. Player Reset boots from
the current ROM with the prepared media.
Debugger cold and warm resets, guest RESET and keyboard reset retain their
existing hardware behavior.

The native library shows each game's named **Start states**. Choose **Add to
start states** on an available save or current quicksave, enter a name and
confirm. Cancel leaves the collection as it was. Choose **Load** on a named
row to [restore the recorded machine and mounted disks](SaveState.md#player-progress).
A missing or unreadable file, invalid catalog metadata or foreign game
association disables **Load** and shows the reason. When the player chooses
**Load**, the app reports an incompatible machine state or a missing required
source without replacing the live machine. The other rows remain usable.
**Rename** changes the label.
**Delete** starts a ten-second host-time countdown with **Undo**, which remains
available as the player navigates. The app removes the selected entry and its
owned file once the deadline expires. Closing before the deadline cancels
the deletion and keeps the entry and its file. Normal boot and Reset continue
to use startup assignments.

A fresh mount uses the selected disk's configured write preference. A disk
with no preference starts protected. A toggle applies to that mount, and
saved progress records the requested protection for each drive. The guest
stays protected until the storage owner grants access. Clearing **Read only**
on a readable mount keeps its data and drive position. A successful change
that enables writes signals a disk change so the guest can read the new state.
If the request fails, the disk stays mounted and protected. A native mount
holds its file reservation throughout, including while read-only. File access,
permissions and a valid path to the mounted disk still govern whether
guest writes can reach storage.

On Windows, the native app requires the player to eject every mounted disk
from the game before renaming its directory, including read-only disks. The
app identifies the disks to eject and leaves the live game and directory
as they were. On Unix, the player sets writable drives to **Read only** or
ejects their disks before renaming the directory. Protected disks can stay
mounted. The owner checks that the new paths identify the same files before
using them. [Disk publication and mount access](../Floppy.md#durable-disk-images)

When the player replaces a disk, the worker confirms ejection before the host
looks up and reads the replacement. The GUI host layer validates the image
and prepares tracks for the live video standard. It queues the tracks with
the disk identity and requested protection. The worker accepts them only
for the current selection and machine generation. The
replacement can proceed while an earlier write attempt is pending. The host
checks that an attempt still has access to its original target. It reports an invalidated attempt against that
disk and keeps the replacement independent of the old write. A failed
replacement leaves that drive empty and protected. A canceled or unchanged
selection leaves the drive as it was. Startup, insertion,
replacement, Reset and load allow one mount per disk, including read-only
mounts. Reset and load prepare the complete set of drives before changing
the live machine. Reset keeps protection
and access for an unchanged mount. A failed Reset or load leaves the running
session intact.
[Disk publication and mount access](../Floppy.md#durable-disk-images)

When the host cannot look up or read an image, it opens an **OK** dialog
with the cause, drive and disk when known. The same dialog displays an image
validation or drive error from the corresponding worker reply. A disk that
fails these checks stays unmounted. A delayed result for a superseded
selection or machine cannot open a dialog or install a disk.

Choosing **Eject / Empty** queues the ejection. The worker processes it at its
usual cadence, independently of outstanding recordings. When the host receives
a recording for storage, it checks that the original drive still holds the
original disk under the same mount and that its bound target is valid.
A refusal preserves the image and identifies the original drive, disk and
cause in the log and lower console.

Runtime write failures open the log console below the picture in Game on
either host and in native Studio. The console retains
the latest 100 reports in memory and shows
the operation, cause, drive and disk when applicable, and what storage outcome
is known. Each failed attempt appears once across polls and view changes.
Game or Studio keeps its run or pause state, and later valid operations can
proceed.

On desktop, the app appends one text entry for each failed runtime floppy
recording to `floppy-errors.log` in the selected profile directory or, by
default, in its per-user application data directory.
Each entry records the operation, available drive and disk, cause and known
publication outcome. The app writes entries in report order independently
of emulation and game progress. The file keeps successful entries even
when the console replaces older reports. Normal shutdown finishes the
queued attempts, and the next launch appends to the same file. If an
append fails, the log writer sends a best-effort report directly to the
GUI through the existing event queue. The report identifies the original
drive and disk when available and counts toward the console's 100-message
history. The writer makes one attempt per entry and play can continue.
On the web, the app shows the runtime floppy report in **Storage errors**
and writes it to the developer console without checking the result.

A sector track prepared for a different video standard remains mountable.
The app shows a **Disk timing warning** dialog naming the drive and both video
standards. The desktop app appends a warning entry to `floppy-errors.log`.
The web app writes the warning to the developer console.

Each confirmed filesystem space or IndexedDB quota exhaustion failure opens
**Storage errors** in the active view or screen and adds one report. The app
or tab stays open in its current view and the machine keeps its current run
or pause state. Gameplay and commands follow their ordinary rules. A failed
write preserves the last committed data when storage confirms that the new
write did not commit. The app does not retry the failed attempt. Subsequent
operations, including ordinary close, follow their usual rules.

In a native library session, click **Screenshot** in the player panel to save
the Amiga image displayed at the time of the click.
The player saves the whole image at its source dimensions and colors, including
edges clipped by the viewport. Each click creates a new PNG in `Screenshots/`
under the active game's directory, even after browsing another game. The player
publishes the PNG only after the whole file is written. A successful capture
displays no notification. If capture fails, the player reports the error, the
game remains usable, and existing PNGs stay intact. Manual and browser sessions
do not offer this action. Screenshot has no keyboard shortcut.

**Cover** follows **Screenshot** in the regular and compact player controls for
a native library session. It captures the same complete displayed frame and
replaces `cover.png` beside the active game's `game.json`. Numbered screenshots
and save previews have separate destinations. When another artwork path or
conventional JPEG takes precedence, the player changes only the manifest's
`artwork` field to select the PNG. When `cover.png` already wins, the manifest
keeps its original bytes. Other artwork files remain available. The new cover
appears on return to the library.

A failed frame capture or PNG write leaves the previous cover and manifest
intact. If the PNG is complete but the manifest update fails, the old manifest
still selects the previous artwork and the player reports that it saved the
PNG but could not select it. The session remains usable and the player can
retry. Cover is available only in the native library player.

Each connected drive has a fixed-position activity light beside its DF label.
The light comes on when the [floppy drive](../Floppy.md#autonomous-adf-reads-and-continuation) starts a seek, emits a READ
pulse or accepts a write sample on its surface. A seek can start with the drive
empty and its motor off. Writing includes erasing a pulse and writing the
existing value.

The machine owner collects activity from all four drives when a receiver
field completes, even if the GUI skips the picture. It also collects when
execution stops and after a Studio step that advances the machine. Each
drive with activity advances its wrapping sequence once. A quiet field keeps
the last sequence available to a delayed GUI. The GUI lights the drive for
120 ms each time it observes a new sequence. Reset and successful load
clear prior activity and the visible hold. The first event after either
boundary starts a new hold even if the GUI missed the initial idle report.

In the native app, Game and Developer Studio each own their layout, controls,
dialogs, screen drawing and display texture. The application routes window
events and supplies
machine status and video to the active view. It retains the latest coherent
image so the incoming view can display it while the machine is paused. A new
image updates the active texture. The inactive texture only catches up when
its view returns. Both views operate the same machine.

In the native app, press **F12** to switch views. A controller can switch views with
the button assigned to **Open developer view** under **Controller shortcuts**
in Configurations. Developer Studio also offers **Game View**.

The browser build runs the Player and its Web Worker. Studio layouts, commands,
inspection and the debugger crate belong to the native build. A saved Studio
preference opens the normal Player entry. The browser does not reserve F12
for Studio and has no **Open developer view** action.

In the native app, the owner keeps the live machine, media and save resources across
views. Each switch keeps the runtime generation and has its own acknowledgement.
Requesting a switch immediately blocks new guest input, releases capture and
held controls, and discards queued gameplay input. Playback stops immediately.
A held control needs a fresh press. A selected gamepad first needs to return
to neutral. Choosing the current view leaves its controls alone.

The current view remains on screen and runs its ordinary pause before the
owner acknowledges the switch. Run or Step Frame finishes the current video
field. A CPU halt, a matching Studio breakpoint or a guest RESET can end the
wait earlier. Studio cancels an active line step between bounded execution
slices. If the machine is already paused, the owner opens the requested view
at the current color-clock tick (CCK). Returning to Game restores the live
CPU if the developer browsed history. After accepting the stopped view switch,
the GUI requests the exact picture for the incoming view. After an ordinary
view switch, the destination stays paused until the player chooses Run or Resume. A
successful Library boot opens Game with playback running. An ordinary Library
load follows the manual pause state when the player chooses **Load**.

Game and Studio accept input and supply fresh samples to an available host
sound consumer only during acknowledged continuous Run. Guest input and host
sound stop when the player requests a stop, during pause and during explicit
steps. Paula still generates samples during steps. The roadmap tracks support
for playing sound on native hosts and in the browser.
The middle mouse button releases the mouse without pausing. The guest never
receives that button. The optional binding for mouse release starts unassigned,
and F2 ordinarily remains a guest key. During native captured gameplay,
physical Escape follows its guest mapping and leaves the mouse captured.
Pause/resume and quick save/load are configurable and start at F5, F6 and F9.
Reset has no keyboard shortcut. Debugger stepping shortcuts are fixed and work
only in Developer Studio.

Studio inspection and commands become available after the owner acknowledges
the switch into Studio. The owner rejects Studio requests
submitted for an older view or while Game is active. Game selects its
machine execution loop before each slice. That loop bypasses breakpoints,
disassembly, trace collection, CPU history and memory diff snapshots. On return, previously collected history is still available.
Game adds a progress autosave after each ten seconds of active Game time.
The Game toolbar shows **Progress saved** after **Save** or **Quick save**
commits. A successful autosave is silent. A failed autosave appears under
**Storage errors**.
Studio keeps its existing debugger history and save actions. In both views, chip clocks, video and
interrupts keep advancing when the CPU is stopped. A CPU halt ends Run.

During continuous Run in Developer Studio, inspectors keep the last prepared
register and CPU status values, disassembly, memory, history and toolbar
CCK/instruction labels. The Amiga image, FPS and execution controls remain
live. Editing, browsing new inspection data and navigating history are inactive
until the machine pauses. Repaints and resizing lay out the retained data
without rereading the machine or rebuilding diagnostic text. After the player
requests Stop, the inspectors keep showing the prepared data until execution
stops. They then refresh from current state.

Explicit instruction, CCK, line and frame steps still collect diagnostics and show
the resulting state. Reset, state loading and paused edits refresh the view
using the accepted command result and matching data. Enabled breakpoints check the
current CPU state and stop before the matching instruction, even before a
field completes.

## Application and debugger layout

Developer Studio places the top bar above a left dock for CPU state, a central
workspace for the screen and code, and a right dock for memory and tools. Both
side docks can be resized. In a wide window, the central workspace displays
the disassembly separately from the screen, with the screen and history
controls above the execution trace. In a narrower window, the screen, history
controls and disassembly stack vertically in the central workspace. Drag the
horizontal divider below the history controls to resize the screen and history
area. Studio keeps the preferred height when switching layouts and limits the
displayed height to fit the window. In the narrower layout, **Execution Trace
Log** appears in the right dock below **Breakpoints & Watchpoints**. Scroll the
tools area down if the log is below the visible controls.

Both layouts center the monitor image from the frame builder and apply the
selected scale equally to both axes. This preserves the image's own
width-to-height ratio without forcing 4:3.

| Area | Available information and controls |
| --- | --- |
| Top bar | Run, pause at a video field boundary, step one field, raster line, instruction or Color Clock, and step backward through recorded history. Measured video FPS, speed controls and CCK/instruction counters sit beside theme, zoom, image scale and Game View. |
| Left dock | CPU data and address registers, program counter, status register and condition flags, followed by engine status such as bus availability and counters. An optional microcode inspector shows the current execution phase and intermediate CPU state; F8 toggles it. |
| Central workspace | The framed Amiga screen, a history bar for recording and browsing CPU snapshots by step, frame, slider, or CCK position, and a disassembly listing. The listing can follow the current PC or jump to an address, set breakpoints, change the PC, and edit an instruction in place. On wide windows, the trace below the screen lists recent execution; the split between code and screen and the split above the trace are draggable. |
| Right dock | A hex and ASCII memory viewer with address navigation and byte editing. Below it are memory search and controls for PC breakpoints, register conditions, and read/write watchpoint ranges. On narrower windows, the execution trace is also here. |

The execution trace lists recent instructions. The history bar lets the
developer browse CPU states from optional snapshot recording. Recording starts
disabled, and browsing a snapshot leaves memory and the rest of the machine at
their current state. The [debugger roadmap](../../../../ROADMAP.md#debugger-execution-control)
tracks the work to stop execution when a watchpoint matches.

The [debugger specification](Debugger.md) describes these limits, and the
[debugger guide](../../../../docs/debugger.md) lists the shortcuts.

The application starts guest programs from bootable media or restores a saved
session. Its native and browser controls do not inject standalone programs
into guest memory. File and snapshot errors remain visible until dismissed.
An invalid ROM error shows the expected and actual byte counts.

Open **Configurations** and choose **Add Kickstart** to supply a 256 KiB ROM.
Native **Configurations** lists filenames, recognition and support from the
library's JSON inventory. The selector uses the record without opening its ROM.
A recorded choice remains visible if its file disappears. An invalid or unreadable
inventory is reported and protected from changes. Its use is required for
registered choices and ordinary native boot. Saved profiles can retain existing
unregistered references. The browser game uses the Kickstart verified during
packaging.

In the native app, save a choice in the named configuration used by the game.
**Start game** uses that configuration.
For an empty choice, the launch names that configuration and directs the player
to add a ROM if needed, select it in Configurations, save and retry. At
firmware loading, the native app reads the selected ROM and validates its size
and, for a registered ROM, its recorded SHA-256. Launch errors identify the
ROM and report a missing file, a read failure, or the expected and actual
sizes or digests. The player can continue the previous session after a
failed launch. A replacement takes effect after the machine owner confirms
success. **Return to session**, **Pause**, **Resume**
and **Reset** use the current machine's ROM. During a library game, Reset still
prepares the game's startup disks. Adding firmware or changing a configuration's
ROM choice leaves the current machine and progress intact.

In Configurations, **Delete Kickstart** names all saved profiles using the
entry. The player must change or clear each of those choices and save.
An editor draft that still uses the entry also blocks deletion. The application
rechecks both sources of references at confirmation. The confirmation explains
that saved state files may still need the exact bytes. In the native app, successful
deletion removes the managed copy and its inventory record. Refusal,
cancellation or failure preserves the record. The original source and the
active machine are retained. The native app keeps the last successful Kickstart import directory
independently of its disk picker directory and the library root. Cancel keeps
the history. If the remembered folder is absent, the picker uses an existing
parent or its default.

For a [file restore](SaveState.md#4-file-loading-and-restoration), the worker
verifies the recorded ROM and requests the source for each recorded disk. The
application opens each current disk image, prepares its tracks for the saved
video standard and returns them to the worker. The worker validates the
prepared media and installs the saved machine and drives together. The
[firmware catalog specification](../Configuration.md#named-frontend-configurations)
describes recorded ROM choices and the packaged input settings.

## Edit input bindings

Open **Controls** in the browser or **Configurations** on desktop to choose
keyboard, gamepad and emulator shortcuts. Each binding button shows its current host
input. Click it and press a supported key or move the selected controller
input. The editor records one binding at a time. Use **Cancel recording** to
keep the current binding. Focus loss or a selected controller disconnect also
ends recording. Recording consumes the press and release, ignores repeated
events and waits for a held controller input to return to neutral before
recording it. A rejected input explains what to change so the player can
try another. **Save** validates and publishes the configuration draft.

**Emulator shortcuts** lists middle mouse for releasing the mouse and, in the
native app, F12 for switching views. A new configuration has no additional mouse
release key. F12 is reserved. The editor rejects Escape as a new mouse release key
and marks a saved Escape mouse release binding as inactive during native
captured gameplay. The stored binding remains until the player reassigns or
unassigns it.
**Controller shortcuts** shows controller, button and action names. Without
an available controller, the section explains why editing is disabled and
retains the saved assignments. When a controller is available, the player
can select it in place of an unavailable saved connection. Quick save and
Quick load use the running session for both controller and keyboard shortcuts.
Only the native editor offers **Open developer view**.

**Amiga keyboard remapping** sends an alternate host key to a named Amiga key
in one direction. For example, select Amiga Escape and record a spare key.
The destination list includes the four arrows and both keypad parentheses.
A named physical source can be recorded even when it has no default guest
key, as with the Menu key. The saved override uses the source's physical
position for both press and release. A source already assigned to a joystick
or emulator shortcut must be freed first. When a keyboard joystick uses the
arrows, change its bindings or choose a different port source to free them.
Multiple host keys can send the same guest key. The guest receives one press
and a release when the last source is released. Unused host positions follow
the ordinary translation.

**Reusable joystick mappings** offers the WASD preset with J/K for Fire 1/2
and the Arrow keys preset with Z/X for Fire 1/2. The editor names the six
digital contacts and records the horizontal and vertical controller axes
with the existing activation threshold. Existing customized mappings and
configuration selections persist. To delete a mapping, first reassign or
remove all uses. The editor lists each named configuration and retained
active session that still uses it. Deleting or creating a mapping in a draft
takes effect on Save. The browser editor changes the active mappings and
source for a configured joystick. Port device types and the available mapping
entries come from the compiled configuration.

Button descriptions show the fixed key combinations for that action and the
currently active keyboard shortcuts. They reflect the current Pause or Resume
action and retain the description and any disabled reason.

## Input and output

The frontend maps host physical key positions to [Amiga keys](../Keyboard.md)
and sends relative movement and buttons to the [mouse and game port](../Mouse.md). A host
gamepad supplies digital [joystick directions](../Joystick.md) and two fire buttons.

In the native app, the frontend receives keyboard events through eframe's public
external-event-loop API before egui simplifies the key identities. Pointer
input also uses application window events. gilrs supplies controller events
outside the machine owner. Native window keys and browser key events use the
same routing policy to choose a frontend command or guest input. There is no
global keyboard or mouse listener.

Browser DOM callbacks and standard-gamepad sampling run on the main thread.
The gamepad timer targets three samples per field independently of repaint.
The basic adapter forwards transitions reported by the host. Reconstructing
missing host events or A500 matrix ghosting is outside its scope.
[Roadmap item 6.2](../../../../ROADMAP.md#task-6-2) tracks support for original keyboard combinations.

Game and Developer Studio sessions accept physical gameplay keys during
continuous Run in an active window. On the web, the document must have
focus and be visible. Clicking the Amiga image captures relative mouse
movement and buttons. The keyboard works before capture and after mouse
release. The session shows the mouse capture state and how to release it.
The browser can release pointer lock with Escape independently of guest
dispatch. Only keys the host supplies can reach the guest. Choose an
alternate physical source if Windows or the browser handles a key first.

On Windows, the native frontend requests foreground logo-key suppression
for the emulator window while the session is focused, running and using
mouse capture. The left and right Windows keys act as guest modifiers in
this state. Ctrl still invokes application combinations, and F12 still
switches views. The Menu key follows its explicit guest assignment when
the application window receives it.

Switching views releases held Amiga keys, mouse buttons, keyboard joystick
contacts and selected gamepad contacts. Keys held through the switch must be
released and freshly pressed. A held gamepad must return to neutral before
a new direction or button press reaches the guest. Selecting the current
view preserves held input.

Host text editors and dialogs own keyboard input while in use. Otherwise the
frontend gives application commands priority, followed by keyboard joystick
bindings and the remaining guest keys. Accepted gameplay keys bypass widget
navigation and activation. Once a press triggers an application command, the
frontend consumes its repeats and release even if an editor or dialog gains
focus in the meantime. The guest keyboard receives keys that earlier handlers
did not consume. Frontend bindings resolve host positions
independently of guest keycodes, including keys with no Amiga counterpart.
Each event carries its destination port.

A configuration selects mouse, joystick or disconnected independently for
each port. The source is one system pointer, a reusable keyboard mapping or
a selected individual gamepad. The frontend supports only one system mouse.
The user chooses which controller each port uses. If the frontend cannot
identify the original controller or finds more than one match, the user
must choose again. Reconnecting a controller must avoid replaying
stale held input. Changes to the configuration or source, disconnect, focus
loss, pause, reset and load release the affected controls.

Gamepads can drive an active, running session with the mouse free or
captured. Configuration screens, controller assignment, host editors and
dialogs suspend gameplay. Releasing the mouse clears its queued movement and
buttons while preserving quadrature phase, held keys, keyboard joystick
contacts and selected gamepad contacts.

The Library shows the game's named start states, quicksave, autosave and
ordinary saves. The latest committed progress is available as soon as the
catalog loads. A save shows its full-frame preview and creation time, using
the host's regional date and time settings. Browsing the list or preview
leaves the live machine intact. The catalog uses file availability and display
metadata returned by the worker without opening the required media. The
native host checks the selected save before sending a description edit and
again before publishing the replacement. It preserves any file that changed
while the worker prepared the replacement.

**Load** sends the selected document and authorized source candidates to the
worker. The worker reports validation errors in the saved machine or the
required sources. Other entries remain available. While the worker waits
for a source or a disk recording to settle, the GUI stays responsive and
**Pause** can stop the live session. A successful load installs the complete
state and its drives together. On native Player, if the player had manually
paused when choosing **Load**, the restored game stays paused. Otherwise it
starts running. The same rule applies to the current Library entry and a
different entry. Opening **Library** pauses for navigation and preserves the
player's manual pause state. The final reply tells the GUI which session was
installed and whether the worker resumed or stayed paused.

**Save** captures ordinary progress in one action. **Quick save** replaces the
quick slot after success. **Quick load** opens that slot using the same
validation and restore path as the Library. In Developer Studio, the same
shortcuts (`F6` and `F9` by default) save and load the active Library game's
quick slot. A successful quick load from Studio opens Game and resumes play
unless the player had paused the machine manually.

The independent autosave slot updates after each ten seconds spent running in
Game, across suspensions and regardless of emulation speed. Pause, Library,
Configuration and Studio time are excluded. The Library can load both slots.
Only ordinary saves can be deleted. The native Library provides ordinary save
descriptions and its Undo window for scheduled deletion.
[Progress format and restore](SaveState.md#player-progress)

The host sends input immediately through the ordered, bounded gameplay input
queue. The owner admits it at
three evenly spaced times per emulated field, determined by the current
PAL/NTSC and interlace geometry. Initialization aligns the first input grid
with the receiver's field origin. If guest code suppresses synchronization,
the owner uses a bounded nominal-period fallback. If guest beam writes prolong
a field, nominal-period input opportunities continue. Every delivered edge gets
a CCK sample before its successor. Guest software may miss a short electrical
pulse. Keyboard bytes still pass through the controller queue and serial pins.
Mouse quadrature continues at the existing CCK rate without smoothing.

Keys received while the host is setting up input mappings or activating the
keyboard stay queued until the owner can accept them. Focus loss, editor or dialog
ownership, pause and queue overflow discard queued gameplay input and
release controls. Gameplay resumes on fresh physical presses after a key has
been released. An emulator reset, a successful load and a keyboard reset
invalidate the old input generation. A guest RESET during Run or while a line
or field step is in progress also invalidates the input generation and releases
mouse capture and held gameplay controls. Window keyboard buffers and queued
input carry their session generation. Entries from stale generations are discarded.

On native hosts, timestamps let the controller input handler reject samples
older than controller activation. Fresh controller events re-establish state
after resume. Host queues and listeners are runtime handles outside serialized
machine state.

[Denise](../Denise.md) writes the rendered frame to the [frame buffer](../Frame%20Buffer.md).

At 1x, Run follows the configured PAL or NTSC color clock using elapsed host
time. Time spent emulating and rendering counts toward each deadline. The
minus and plus buttons beside **Speed** select 0.25x, 0.5x, 1x, 2x or 4x.
At normal or slower speed, the owner makes each progressive field available as
one picture. In interlace, two consecutive complementary fields supply the
alternating rows of a picture. The viewport keeps its previous picture until
the pair finishes. At 1x this yields about 25 PAL or 30 NTSC interlaced
pictures per second. Moving edges can show the positions from both fields.

At 2x and 4x, both views present at most 50 pictures per real second for PAL
or 60 for NTSC. At each scheduled opportunity the owner selects the newest
complete picture, including one retained from an earlier batch. It can select
a pair while the next pair is still being drawn. If no new picture is ready,
the existing texture stays on screen. A late wake skips expired opportunities.
Host capacity can limit both emulation speed and presentation rate.

The toolbar always displays one FPS value. It counts completed emulated video
fields per host second, including fields that were never presented. It shows
zero while paused. Step Frame and FPS both count individual fields, including
each field of an interlaced image. The input delivery schedule also follows each field.

An ordinary pause finishes the current field. Step Frame advances to the next
completed field, including while the CPU is stopped. Step Line finishes at
the next natural Agnus raster-line rollover. A matching breakpoint or CPU
halt can stop either step early. Pause cancels an active line step between
bounded execution slices. Instruction, CCK and line stepping, breakpoints and CPU
halts can expose partial fields. The frontend owns host timing, texture
allocation and upload.

The [emulation core's audio subsystem](../Audio.md) generates samples.
Before admitting playback on resume, the owner drops buffered samples from
the preceding interval. A paused save or restore retains the unread PCM ring
in the machine snapshot. The roadmap tracks [native and browser playback](../../../../ROADMAP.md#task-6-1)
and [advanced input mappings](../../../../ROADMAP.md#task-6-2) as features still to add.

### Runtime queues

When a player selects **Pause**, the GUI sends a command to the worker that
owns the machine. The worker executes CPU, chip and peripheral work in the
existing CCK order. A reply can accept Pause while the worker is still
finishing the field. The GUI waits for a matching reply or a later status
event that confirms the stop before it requests the stopped picture.

The GUI creates four typed queues through `exchange` and transfers the
worker's four directional endpoints and owned startup values when it starts
the worker. It keeps two senders and two receivers on the host side.

Inside Exchange, the host and the worker use the shared protocol and queues.
The startup gateway hands typed values and endpoints to the native thread or
browser Web Worker. The worker dispatches machine commands and copies stopped
CPU inspection into values the host can retain as the machine changes.

| Queue | Direction | Contents |
| --- | --- | --- |
| Commands | GUI → worker | Run, Pause, speed, stopped-picture requests and other machine actions. Native Studio also sends inspection, breakpoint, register and memory commands. The GUI keeps request identifiers and order and retains rejected submissions for retry. |
| Replies and owner events | Worker → host integration | Each accepted command has one correlated reply in submission order. An owner event can update status without a pending command, for example when Studio reaches a breakpoint. Host integration routes replies and events to their consumers. |
| Gameplay input | Host → worker | Ordered, bounded input events. The input sender uses private admission and generation state so focus, capture and control releases take effect even before the GUI receives the corresponding status. |
| Picture | Worker → GUI | `FrameReady` carries `FrameInfo`, which identifies the picture, and an immutable handle to its raw pixels. Scheduled running pictures and requested stopped pictures use the same message on both targets. |

Status reaches the GUI directly by value in replies and events as fixed-size
`HostStatus` data. A reply becomes visible after the input generation and
control synchronization it promises. The GUI keeps its latest accepted
status and applies request order, machine generation and view checks so an
older message cannot roll it back. A queued picture holds its own buffer and
uses no reply capacity. The worker continues after enqueueing a reply, event
or picture without waiting for the GUI to acknowledge receipt.

The desktop floppy log writer can report an append failure while the
machine is idle. It posts the report to the existing GUI event queue and
requests a repaint independently of worker execution and picture delivery.

### Presenting a picture

The worker draws into one of three reusable raw pixel allocations. Up to two
published handles can reserve allocations, with up to two unread messages in
publication order and at most one dequeued handle held by the GUI. Once both
other allocations are occupied, Run skips publication and draws the next raster
in the writable allocation. CCK and field progression, command handling and
interlace assembly continue under that pressure. Publication resumes when a
buffer is available at a later scheduled opportunity. The browser worker
keeps the raw pixels in shared memory.
[Frame buffer ownership and rotation](../Frame%20Buffer.md#field-assembly-and-snapshots)

On either host, at the earliest available render opportunity the GUI drains
available messages and releases skipped handles. It chooses the newest
eligible picture, converts it, releases the raw handle and updates the active
GPU texture. It converts at most one picture per UI frame, even when egui
repeats layout. Before the first conversion for the session's picture size,
the GUI prepares three reusable color images. It writes the visible rows into
an image it owns exclusively.

When the GUI has selected an eligible replacement, it releases its reference
to the previous picture. A queued upload can still retain the previous image.
There is at most one full upload pending for each view because egui replaces a
queued full update when a newer one arrives for the same texture. Native Game
capture retains the same image as its pending Game upload when both exist.
Studio retains only the texture and its first pixel for filter changes. Thus
the native views can hold up to two images during conversion. Browser Player
can hold one through its pending upload.
If a conversion finds readers on all three images, the GUI thread panics
with a diagnostic that all GUI picture buffers still have readers.

The worker and emulation core leave repaint requests and browser wake messages
to host integration. Host wakes prompt the recipient to service its queues
and carry no status or pixels. The native GUI uses `request_repaint` when it
needs a draw. Browser host integration uses worker messages to prompt the
corresponding GUI repaint. The browser bootstrap supplies the WebAssembly
module and shared memory.

The GUI host layer owns ADF paths, file handles, reservations and browser
storage keys. It uses `floppy_image` to prepare the tracks and the command
queue carries them with their timing and disk identities. The GUI host
retains the associated storage access under the identity used by the accepted
mount. When the worker collects a changed track whose write has ended, it
sends the latest full track with the original mount identity independently
of picture publication. The GUI host layer converts it in memory through
the codec and publishes the updated image under that mount's access rules.
[Disk publication and mount access](../Floppy.md#durable-disk-images)

If the worker accepts a sector track prepared for a different video
clock, the GUI records the warning in its log and shows it in a dialog.
The warning names the preparation and receiving standards and explains
that disk access may behave differently. The mount proceeds.

Reset and successful loads advance the machine generation, which identifies
one machine timeline. The GUI accepts the matching reset or load reply before
displaying pixels for that generation. The next UI frame after the GUI accepts
a successful restore displays the restored pixels for that generation. Pixels
can arrive before their status or reply. The GUI keeps its previous texture until the
new pixels become eligible and preserves the ability to present the latest
valid picture. A failed operation follows its existing machine and image
rules. Guest RESET sends the generation change as an owner event even when
it has no completed picture to publish, so old input is invalidated and
held controls are released.

### Requesting the stopped picture

After the GUI accepts a confirmed stop, including a Pause in either Player or
a native Studio stop, it sends one command for the current picture. A reply
that only accepts Pause or starts a line step does not trigger the request.
A stopped view switch or a successful paused edit refreshes the picture for
the accepted state. In Studio, the GUI sends a separate `Inspect` command
when it needs updated diagnostic data.

The worker sends the command result through the reply and event queue and the
pixels through the picture queue. The GUI checks the accepted request, view,
generation and exact stopped CCK and keeps its previous texture until matching
pixels arrive. It can drop stale unread handles before making the request. If
both other buffers are still occupied, the worker keeps the exact raster in
its writable buffer and retries publication once one becomes available. The
worker can continue to handle commands while the picture waits and needs no
second request to finish publication. A newer Run, timeline change or view
transition invalidates an obsolete request or result.

Observation leaves the guest CCK, beam position, field and pair assembly
unchanged. Step CCK and Step Line show the exact partial raster and preserve
pixels and rows outside the step's rendering, including the other field of
an incomplete interlaced pair. A deliberate repeat request for the same
stopped state yields the same pixels and coordinates. An inspection reply,
picture reply or publication does not start another refresh. Once the GUI
has refreshed, it waits for notifications without polling or repeatedly
sending the same UTC sample.

### Fatal errors and idle scheduling

The GUI and the emulation worker use the shared
[`config::fatal_emulation_error`](../../../../crates/config/src/fatal.rs) helper
for fatal violations of internal invariants. Exhausting the converted-image
pool raises the panic on the GUI thread, outside the worker's error handling.

On native hosts, one outer unwind boundary covers the complete worker loop,
including Run, commands, manual steps and replay. It preserves the first
diagnostic and wakes the GUI. The owner terminates without publishing the
failed slice. Native builds require `panic=unwind` for this behavior.

The browser retains `panic_abort`. Before the trap, the host panic hook sends
its diagnostic to worker-local JavaScript storage. The outer worker handler
forwards that text to the main thread and terminates the worker without
tearing down the Rust stack or TLS. The main thread reports the error without
acquiring the failed owner's locks.

Both hosts keep the first diagnostic visible in the GUI, cancel queued commands
and reject further execution. The native application can close without waiting
for a Shutdown reply from a failed owner. In the browser, the error stays
visible on the page. Both paths leave the partially advanced machine stopped
and prevent it from being saved as a valid snapshot.

Native workers park while waiting for events and use short sleeps between
timed execution deadlines. Browser workers return to their event loop between
bounded slices. Message tasks continue work that is due immediately, and
timers handle future deadlines. The eframe browser runner continues to schedule
animation-frame callbacks while idle and runs GUI logic only when a repaint
is due.

### Native Studio inspection

The worker returns one exchange-owned inspection snapshot of the stopped
machine. It includes CPU registers and status, a detached read-only copy of
physical memory, the clock and retired-instruction total, trace, breakpoints
and timeline details including PCs and CCK positions. Historical CPU snapshots
stay with the worker. The GUI formats, browses, searches and compares owned
data. Disassembly and assembly can use local helpers that work on copied
inputs without a live machine.
Before Run, the owner captures an inspection snapshot of the stopped machine.
During continuous Run, the inspectors keep showing the prepared data. Game
does not request inspector snapshots.

Register edits, memory patches, breakpoints, history, restoration of local
progress and quick actions execute as owner commands. The host handles asset
selection and its local save storage. The active machine's ROM filename
changes after a successful owner reply. The Kickstart import picker directory changes after a
successful catalog import.

At field end or an earlier confirmed stop, the worker sends the latest
complete version of each changed track whose write has ended through the
reply and event queue. A track with an open write stays pending, including
through a Pause. The event identifies the original mount, disk, drive and
track. Eject and replacement discard work for the outgoing mount until its
message enters the host event queue. The host receives events even when
picture publication is skipped or the GUI is idle. Host storage attempts for
the same binding proceed in delivery order. The machine can keep running
or finish a requested Pause at the usual field boundary while storage is
pending.
The native host publishes to the bound file. The browser publishes complete
image revisions through IndexedDB. [Disk publication and mount access](../Floppy.md#durable-disk-images)

### Startup, shutdown and real-time clock

The native worker constructs the machine on its thread and owns the debugger
when Studio needs it. On both targets the GUI supplies typed startup values
including the requested view, configuration, UTC and battery values and any
startup media. The worker reports its first accepted status through the reply
and event queue. The lifecycle handle manages the worker and reports transport
or startup errors.

The browser initializes one main Wasm instance and one worker instance that
shares its memory. The worker receives its endpoints and startup data once and
constructs the machine there. [The launcher](../../../../tools/web.py) rebuilds the Rust standard library with
atomics and exports thread-local initialization data. Trunk provides the
required isolation headers and disables its automatic second initializer.
Early wake messages signal work that stays in the shared queues until the
worker finishes its single initialization.

Worker shutdown drops the owner and releases its stack and thread-local
storage before sending its shutdown acknowledgement. The final RTC battery
value reaches the GUI through the reply and event queue. On native close,
the application waits asynchronously for that value before normal persistence.

On the first UI pass after its latest coherent UTC sample changes, the
frontend refreshes the [RTC's](../RTC.md) UTC seconds. The same rule applies during
paused inspection and when execution resumes. The frontend keeps one
outstanding clock command at a time. Native uses the system UTC clock, and
the browser uses `Date.now()`. Both round down to whole Unix seconds, including
fractional timestamps before the epoch. At startup, the frontend reads any
saved RTC battery offset from host application storage under `rtc_battery`.
During normal application persistence, it writes the current offset to the
same key. Machine snapshots exclude the offset.

## Contextual help

Each view opens its own bundled Markdown guide offline. Browser Game View
opens **Playing in your browser**, **Controls** opens **Controls**, and
**Game & saves** opens **Game & saves**. Desktop Game View opens **Playing on
desktop**. The desktop Library, configuration editor and Developer Studio
open **Game Library guide**, **Configurations guide** and **Developer Studio
guide**, respectively. Native Developer Studio also offers appearance settings.

If there is room for the view and its essential controls, Help opens a
scrollable side panel beside the content. In a tighter layout it opens a
shorter scrollable panel below the content. **Close** remains visible while the
guide scrolls and restores the space it used. Help starts closed when the user
enters a view, closes on a screen change and starts at the beginning whenever
the user opens it again.

Reading Help preserves execution, drafts, selections and normal keyboard and
mouse behavior. Release a captured pointer as usual to use Help, then click
the display to capture it again. The display keeps its existing scaling rules.
Game View Help offers **Open controls** in the browser and **Open
Configurations** on desktop. The shortcut opens the input editor under the
normal navigation rules, pausing the machine and releasing capture.

Every inspectable or interactive element in a dock, panel or modal dialog
provides hover help. The help explains the field or action where it appears.
Complex hardware fields group related bits or values so the developer can
understand the displayed state in the application. The
[Debugger specification](Debugger.md#inspecting-code-and-memory) identifies the
sources for Studio's hardware and execution descriptions.

## Scaling and appearance

The interface uses logical sizes so controls and text remain readable at different desktop DPI settings and browser zoom levels. Interface zoom is separate from the Amiga image scale.

Each view has an **Image scale** selector with **Fit (smooth)**, **0.5x**,
**1x**, **2x**, and **4x**. The default, Fit, scales the complete image uniformly
to fit the display area and uses bilinear filtering. Fixed scales use
nearest-neighbor filtering and count physical host pixels per framebuffer
sample, independently of interface zoom and host DPI. Their origin aligns to
the host pixel grid. If the image is larger than its display area, the GUI
keeps the selected scale, centers the image and clips it to that area. There
is no automatic shrinking, no scrollbars and no separate filter control.
Each view saves its own image scale, interface zoom and theme. On first load,
previously saved common appearance settings initialize both views.

Image scale changes take effect while paused or running and affect only host
presentation. The machine state and framebuffer samples stay as they were.
Changing the filter during an unfinished field keeps the previously presented
image.

The GUI offers dark, light and Classic Amiga Workbench 1.3 palettes. Dark is
the default palette. The interface honors the framework's host style at
startup under the default setting. If the player chooses a palette, it takes
precedence. Session manager uses Game's saved appearance settings through
its own theme path. Palette changes take effect during use. The machine keeps
its current emulation state. The same scaling and appearance rules apply in
the native app and in the browser.

Studio highlights changed register and memory values and marks the active
instruction with a distinct foreground and background. High-contrast condition
code (CCR) badges show flag values and let the developer toggle flags while
editing is available. Red dots in the disassembly margin mark breakpoints.
The active palette supplies the colors for each cue.

## References

- [General Architecture](../General%20Architecture.md): Machine ownership and the boundary between emulation and host presentation.
- [Debugger](Debugger.md): Execution and inspection behavior behind the debugger view.
- [egui best practices](../../../../.agents/references/egui-best-practices.md) describes frontend implementation and layout ownership.
- [Host key mapping](../../../../crates/gui/src/host_keys.rs): Physical positions to Amiga codes.
- [GUI source](../../../../crates/gui/src/gui.rs): Native and browser entry points, view state, and layout modules.

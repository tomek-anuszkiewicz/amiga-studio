# Game View player guide

Game View shows the running Amiga. Use the controls beside the display to
pause play, change disks and save progress. In a narrow window, expand
**Game controls** below the display.

## Play and pause

Click the Amiga display to capture the mouse. Press the middle mouse button
to release it so you can use the emulator's controls. The keyboard and
controller keep working while the running game has focus.

In the native app, `Escape` goes to the Amiga while the mouse is captured. In a
browser, `Escape` can release the pointer. Windows or the browser may keep
some keys for its own shortcuts. On Windows, the app requests use of the
Windows keys as Amiga modifiers while the game is focused and the mouse is
captured. If a key never reaches the game, choose **Open Configurations**
from Game View Help and open Help there to set up a spare key.

Choose **Pause** to stop at the end of the current video field, or
**Resume** to continue. The default shortcut is `F5`. **Reset** reboots
and starts running. A Library game returns to its startup disks. A browser
session keeps the disks already inserted. If a library
startup disk cannot be mounted, Game View reports why and keeps the current
game.

In the native app, choose **Library** to pause the current session and browse
games. Choose **Return to session** to go back to that paused machine.

In the browser, **Amiga 500 Player** opens **Manual setup**. Choose **Start**
after supplying your Kickstart and any disks you want to use. Open **Help**
in Game View for play and in **Configurations** for setup.

## Adjust the display

- Choose **Fit (smooth)** under **Image scale** to fill the available space while keeping the Amiga image in proportion.
- Choose a fixed scale for sharp pixels. At larger scales the image stays centered and the window may clip its edges.
- Choose a different percentage in the toolbar to resize the controls, or use **Theme** to change their colors.

## Change a disk

1. Release the mouse and open the selector next to the drive the game asks for, usually **DF0:**.
2. Select an available disk to insert it, or choose **Eject / Empty**. The drive shows the new disk name or **Empty**.
3. If the game prompts you to continue after the swap, click the Amiga display and follow its prompt.

During play you can choose from disks made available for this game. To
add disks or change the startup assignments for a native library game,
see Help in **Library**.

Leave **Read only** checked to protect the mounted disk. If the Amiga needs to
write and the app has write access, clear the box in Game View. Browser play
writes to the selected ADF. Library play writes to the game's copy. Disks read
directly from archives stay protected.

For browser play that needs write access, choose **Select disk...** in
**Manual setup** before you start. Select a plain `.adf` file and grant write
access if the browser asks. To try again after denying access, select the
file again in **Manual setup**. If the browser denies access or the picker
only opens files for reading, Game View keeps **Read only** checked and
disabled.

Changing or ejecting a disk checks its **Read only** box again. If a disk
write fails, the controls show the affected drive and file. Choose **Retry
write** to try again, or **Discard write** to keep the last valid file and
continue without that write.

## Save and load progress

Use **Quick save** to capture your progress and **Quick load** to resume
from it. The default shortcuts are `F6` and `F9`. When you quicksave a
native library game, its previous quicksave stays in the saved progress
list. **Quick load** opens the latest quicksave. In the browser, the app
keeps one quicksave in memory. Starting a new machine
or closing the app clears it.

To resume an earlier native save, select its game in **Library** and
choose the entry under **Saved progress**. A load restores the saved drives
and **Read only** settings using the current disk images. If a Library save
needs a missing Kickstart, choose **Supply Kickstart for restore** in
**Configurations** and select the matching ROM. A failed restore leaves the
current game intact.

## Capture a screenshot or cover

During a native library game, choose **Screenshot** to save the complete
Amiga image as a new PNG in the game's `Screenshots` folder. Choose **Cover**
to use the image on the game's Library tile. The new image replaces the
previous captured cover.

## Boot a disk

In the native app, use [the Library](game-library.md) to add a game and start its
managed disk. In the browser, choose a configuration and a Kickstart ROM in
**Manual setup**. Use **Select disk...** beside **DF0:** to supply a boot
disk, then choose **Start**.

If the ROM selector is empty, open **Configurations**, choose **Add Kickstart**
and select your ROM file. Return to **Manual setup** and select the added ROM.
For details, see the **Kickstart** section in **Configurations** Help.

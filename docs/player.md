# Game View player guide

Game View shows the running Amiga. Use the controls beside the display to
pause play, change disks and save progress. In a narrow window, expand
**Game controls** below the display.

## Play and pause

Click the Amiga display to capture the mouse. Press the middle mouse button
to release it so you can use the emulator's controls. The keyboard and
controller keep working while the running game has focus.

On desktop, `Escape` goes to the Amiga while the mouse is captured. In a
browser, `Escape` can release the pointer. Windows or the browser may keep
some keys for its own shortcuts. On Windows, the app requests use of the
Windows keys as Amiga modifiers while the game is focused and the mouse is
captured. If a key never reaches the game, choose **Open Configurations**
from Game View Help and open Help there to set up a spare key.

Choose **Pause** to stop at the end of the current video field, or
**Resume** to continue. The default shortcut is `F5`. **Reset** reboots
and starts running. A library game returns to its startup disks, and a game
started from **Manual setup** keeps the disks already inserted. If a library
startup disk cannot be mounted, Game View reports why and keeps the current
game.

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
add disks or change the startup assignments for a desktop library game,
see Help in **Library**.

Leave **Read only** checked to protect the mounted disk. If the Amiga needs to
write and the app has write access, clear the box in Game View. Manual play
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
desktop library game, its previous quicksave stays in the saved progress
list. **Quick load** opens the latest quicksave. For a game launched from
**Manual setup**, the app keeps one quicksave in memory. Starting a new machine
or closing the app clears it.

Choose **Export state…** in Game View on desktop or in a browser Manual
session to make a file you can keep or move. Choose **Import state…** to open a compatible file,
then choose **Resume** to continue.
A load restores the saved drives and their **Read only** settings. It
rereads the current disk images. Keep the saved disks available and keep
the exact copy of Kickstart, the Amiga's startup firmware, used to create
the file. A failed restore leaves the current game intact.

- **Desktop**. For an older save, keep the matching Kickstart in the library or supply a copy through **Supply Kickstart for restore** in **Configurations**. To resume an earlier library save from its list, see Help in **Library**.
- **Browser**. On a fresh page, open **Configurations** and use **Add Kickstart** to supply the matching ROM. Open **Manual setup** and use **Select disk...** to supply the required disks under their original filenames. If you have two disks with the same name, assign each to its saved drive. Choose **Return to session**, then **Import state…** in Game View. This opens the machine in the save file.

## Capture a screenshot or cover

During a desktop library game, choose **Screenshot** to save the complete
Amiga image as a new PNG in the game's `Screenshots` folder. Choose **Cover**
to use the image on the game's Library tile. The new image replaces the
previous captured cover.

## Boot a disk from Manual setup

To boot from a disk without creating a game entry, open **Manual setup**.
Choose a configuration and a Kickstart ROM, use **Select disk...** beside
**DF0:** to supply a boot disk, then choose **Start**.

If the ROM selector is empty, open **Configurations**, choose **Add Kickstart**
and select your ROM file. Return to **Manual setup** and select the added ROM.
For details, see the **Kickstart** section in **Configurations** Help.

# Playing on desktop

Game View shows the running Amiga. Use the controls beside the display to
pause play, change disks and save progress. In a narrow window, expand
**Game controls** below the display.

## Play and pause

Click the Amiga display to capture the mouse. Press the middle mouse button
to release it so you can use the emulator's controls. The keyboard and
controller keep working while the running game has focus.

In the native app, `Escape` goes to the Amiga while the mouse is captured.
On Windows, the app requests use of the Windows keys as Amiga modifiers while
the game is focused and the mouse is captured. If a key never reaches the
game, choose **Open Configurations** from Game View Help to set up a spare key.

Choose **Pause** to stop at the end of the current video field, or
**Resume** to continue. **Reset** restores the game's startup drives and
reboots the Amiga. If a startup disk cannot be mounted, Game View reports
why and keeps the current game.

Choose **Library** to pause the current session and view available progress.
You can also open the configuration editor from there. Choose **Return to
session**, then **Resume**, to continue on the same machine.

## Adjust the display

- Choose **Fit (smooth)** under **Image scale** to fill the available space while keeping the Amiga image in proportion.
- Choose a fixed scale for sharp pixels. At larger scales the image stays centered and the window may clip its edges.
- Choose a different percentage in the toolbar to resize the controls, or use **Theme** to change their colors.

## Change a disk

1. Release the mouse and open the selector next to the drive the game asks for, usually **DF0:**.
2. Select an available disk to insert it, or choose **Eject / Empty**. The drive shows the new disk name or **Empty**.
3. If the game prompts you to continue after the swap, click the Amiga display and follow its prompt.

The Player rejects a disk that is already mounted in another drive, even in
read-only mode. If you select it as a replacement, the target drive ends up
empty and the disk stays in its original drive. To move the disk, choose
**Eject / Empty** in its current drive before selecting it in the target drive.
To add disks or change the startup assignments for a native library game,
see Help in **Library**.

Leave **Read only** checked to protect the mounted disk. Clear the box when
the game needs to write. Each insertion uses the preference set by the author.

Native play writes to the managed ADF in the Library.

If the app rejects a media change, it shows the cause in a dialog. The
**Storage errors** panel below the picture describes failed writes. If storage
runs out of space, the app opens **Storage errors** on the current screen
and keeps the session open. Read the failed operation and its result there.
You can continue playing or use the available controls.

## Save and load progress

Click **Save** to keep an ordinary save. **Quick save** updates the quick
slot after the save succeeds. Use **Quick load** or its configured shortcut
to load that slot. Game View updates the autosave slot once per ten seconds
of running time, even at a different emulation speed.

Open **Library** to choose a named start state or any save, including the
quick and autosave slots. Use the date and preview to identify the save you
want. Loads restore the saved drives and **Read only** settings with the
latest committed disk contents. If the load fails, the current game stays open.

If a native Library save needs a missing Kickstart, use **Supply Kickstart for
restore** in **Configurations** to select the matching ROM.

## Capture a screenshot or cover

During a native library game, choose **Screenshot** to save the complete
Amiga image as a new PNG in the game's `Screenshots` folder. Choose **Cover**
to use the image on the game's Library tile. The new image replaces the
previous captured cover.

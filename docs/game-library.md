# Game Library guide

The native app opens to the Game Library. Type part of a name in
**Filter games**, then select a game to see its launch options and saves.
Clear the field to see all games. The list and covers refresh when the
library files change.

## Add or edit a game

Open **Configurations**, choose **Choose library directory...**, select a
writable folder and choose **Save**. A new library starts with the
**Standard A500** configuration. Open **Help** in **Configurations** for
instructions on creating another profile.

1. Choose **Add game**, or select an existing game and choose **Edit game**. Enter a **Game name** and select a saved **Configuration**.
2. Choose **Add disks...** and select one or more ADF, ZIP or 7z files. The editor lists the disk images it can use. Open the picker again to add more.
3. Check **Allow writing on insertion** beside each disk the game may change. The app starts other disks protected. Under **Startup disks**, assign each disk to at most one connected drive. For a bootable first disk, choose **DF0**. Leave the other drives **Empty** unless the game needs them.
4. Choose **Save game**. The Library shows the game with its new settings. The app copies the ADFs into the game's folder, so you can move the original files afterward.
5. To boot the disk, select the saved game and choose **Start game**. If the app asks for Kickstart, open **Configurations**, choose **Add Kickstart** and select your ROM file. Select that ROM in the named configuration and choose **Save**. Return to the Library and choose **Start game** again.

The editor accepts standard 880 KiB ADFs, single-revolution Extended ADFs
and unencrypted archives containing supported images. **Disk already added**
means you already saved the same image with the game or added it in this edit.
If two different images share a filename, the editor keeps the earlier one.
Choose a source with a different filename. If the earlier image is still in
the draft, you can select **Remove from draft** beside it and add the other
image again.

You can enter a description and use **Choose image...** under **Cover
image (optional)** for a JPEG or PNG. You can also paste an image with
`Ctrl+V` (`Command+V` on macOS) outside a text field. Saving keeps a copy
of the image with the game. Renaming moves the whole game folder and
preserves the saves, start states and disk assignments. Before renaming a
game on Windows, return to Game View and choose **Eject / Empty** for every
mounted disk from that game, including read-only disks. On Unix, check
**Read only** for any writable disk or eject it. Then return to the Library
to rename the game. **Cancel** discards your unsaved changes.

## Start the game

Select the game and choose **Start game**. Game View opens and boots with
the configured startup disks. To continue from saved progress, select an entry
under **Saved progress** or **Start states**.

If you see **Configuration missing**, choose an existing profile and
select **Save reference and continue** to save that choice and retry.
Create a profile in **Configurations** if there are none. For Kickstart
setup, follow the boot steps under **Add or edit a game**.

Changing startup disks affects the next normal boot or **Reset**. For a
disk swap during play, see Help in **Game View**.

Choose **Library** in Game View to pause the current session and browse
games or open **Configurations**. Choose **Return to session** to reopen
the same paused machine, then **Resume** to continue playing.

## Manage saved progress

Select a game and find **Saved progress** below its launch controls.
Choose **Load state** beside a save to return to Game View. If you had manually
paused that game, select **Resume** to continue. In Game View, **Save** creates
an ordinary entry. **Quick save** replaces the quicksave slot after a successful
write. The app updates the autosave slot after each ten seconds of running
time in Game View. The Library shows both slots above ordinary saves. The app
shows why damaged or incompatible saves cannot open.

Choose **Edit description** to change a save's label. You can view the
preview and edit the label even if the required disk images are unavailable.
Choose **Delete save** beside an ordinary entry to start a ten-second countdown.
Select **Undo** or close the app before the countdown ends to keep the save.
Before renaming the game, wait for each save deletion countdown to end or choose
**Undo** for that deletion. A failed slot update keeps the most recent successful
timestamp, preview and state. Previous quicksave files appear among ordinary
saves.

## Keep named start states

1. Choose **Add to start states** beside a save or the marked **Quicksave**. This action is also available on the saved progress list in Game View.
2. Enter a **Start state name**, such as Intro or Level 1, and choose **Add start state**. The game keeps its own copy even if you later remove the original save.
3. In the Library, find **Start states** for the game and choose **Load** with the name you entered. Game View opens with the saved disks mounted.

A missing or incompatible state disables its load button. If the matching
Kickstart is missing, the app reports it when you choose **Load**. Use
**Rename** to change the label or **Delete** to remove the named copy. You
have ten seconds to choose **Undo**, even if you keep browsing the Library.
Closing the app within that time also keeps the start state. To load one,
choose **Load** on its row. Use **Start game** for the game's usual launch.

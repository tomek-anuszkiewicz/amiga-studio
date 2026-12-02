# Game Library guide

The desktop app opens to the Game Library. Type part of a name in
**Filter games**, then select a game to see its launch options and saves.
Clear the field to see all games. The list and covers refresh when the
library files change. To choose a library folder or create a profile,
see Help in **Configurations**.

## Add or edit a game

1. Choose **Add game**, or select an existing game and choose **Edit game**. Enter a **Game name** and select a saved **Configuration**.
2. Choose **Add disks...** and select one or more ADF, ZIP or 7z files. The editor lists the usable disk images in the draft. Open the picker again to add more.
3. Under **Startup disks**, choose a disk for a connected drive. For a bootable first disk, choose **DF0**. Leave the other drives **Empty** unless the game needs them.
4. Choose **Save game**. The Library shows the game with its new settings. The app copies the ADFs into the game's folder, so you can move the original files afterward.

The editor accepts standard 880 KiB ADFs and single-revolution Extended
ADFs. Use unencrypted archives. **Disk already added** means the image
matches one already in the game or draft. If two different images have
the same filename, the editor keeps the earlier one. Choose a differently
named source, or use **Remove from draft** to replace a pending copy.

You can enter a description and use **Choose image...** under **Cover
image (optional)** for a JPEG or PNG. You can also paste an image with
`Ctrl+V` (`Command+V` on macOS) outside a text field. Saving keeps a copy
of the image with the game. Renaming moves the whole game folder and
preserves the saves, start states and disk assignments. **Cancel**
discards your draft.

## Start the game

Select the game and choose **Start game**. Game View opens and runs with
the startup disks. An older game with an initial state can resume that
state instead. Choose **Boot normally without initial state** if you
want to boot from disk or the old state is unavailable.

If you see **Configuration missing**, choose an existing profile and
select **Save reference and continue** to save that choice and retry.
Create a profile in **Configurations** if there are none. If a launch
asks for Kickstart, see the Kickstart section in **Configurations** Help.

Changing startup disks affects the next normal boot or **Reset**. For a
disk swap during play, see Help in **Game View**.

## Manage saved progress

Select a game and find **Saved progress** below its launch controls.
Choose **Load state** beside an earlier save to return to Game View and
resume from that point. The current quicksave appears first, with older
saves listed below it. The app shows why damaged or incompatible saves
cannot open.

Choose **Edit description** to change a save's label. You can view the
preview and edit the label even if the required disk images are unavailable.
Choose **Delete save** to remove a save. You have ten seconds to select
**Undo**. Closing the app during that time also keeps the save. Finish or
undo pending save deletions before renaming the game. If deletion removes
the file but fails to clear the quicksave designation, **Quick load** may
report **Saved game state not found**.

## Keep named start states

1. Choose **Add to start states** beside a save or the marked **Quicksave**. This action is also available on the saved progress list in Game View.
2. Enter a **Start state name**, such as Intro or Level 1, and choose **Add start state**. The game keeps its own copy even if you later remove the original save.
3. In the Library, find **Start states** for the game and choose **Load** with the name you entered. Game View opens and resumes with the saved disks mounted.

A missing or incompatible state disables its load button. If the matching
Kickstart is missing, the app reports it when you choose **Load**. **Rename**
changes the label. **Delete** removes the named copy after a ten-second
**Undo** period that continues as you browse the Library. Closing the app
within that time keeps the start state. Named states load from their own
rows. Use **Start game** for the game's usual launch.

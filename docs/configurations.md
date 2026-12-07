# Configurations guide

<!-- browser-only-start -->

## Edit controls in the browser

Open the game's **Library**, then **Configuration**. Adjust mouse sensitivity,
record emulator or controller shortcuts, or change which host keys reach the
Amiga keyboard. For a joystick port, choose a keyboard mapping or a connected
controller and edit its mapping. If the controller disconnects, choose another
source there. **Save** applies the controls and remembers them for this game
when you reopen it in the same browser profile. **Cancel** discards your edits.
Choose **Return to session**, then **Resume**, to continue play.

The game's package supplies the hardware, startup disks and each port's device
type. To change those choices for the package, edit the game in the native app
and rebuild it.

<!-- browser-only-end -->

<!-- native-only-start -->

## Choose hardware in the native app

In **Configurations**, choose a saved profile or select **Create configuration**
and enter a **Name**. A profile stores hardware and control settings you can
reuse. Choose a Library directory first if the profile controls are unavailable.

Choose **Hardware** for the amount of Amiga memory and **Video** for the
PAL or NTSC timing your software expects. The internal drive, **DF0**,
is always connected. Check **DF1: connected** through **DF3: connected**
for any external drives you plan to use.

Choose **Save** to keep edits to all profiles you changed. Hardware, video,
Kickstart and drive changes apply the next time you launch a machine.
You can change controls for the current machine by editing its named profile
in the Library where it was launched. Choose **Return to
session** to reopen the machine, then **Resume** in Game View to continue.

**Cancel** discards your profile edits and returns to the previous screen.
If you leave with unsaved edits, choose **Save**, **Discard** or **Keep
editing**. If saving fails, the draft stays open for correction.

## Kickstart

Kickstart is the Amiga's startup firmware. Supply your own complete
256 KiB Kickstart ROM file.

1. Choose **Add Kickstart** and select the ROM file.
2. Select the named profile that will use it. If a failed launch named a profile, select that one.
3. Choose the added image in the **Kickstart** selector and select **Save**.
4. Retry **Start game** from the Library.

The selector shows two labels. **Recognized official release** means the image
matches the size and SHA-1 digest of Kickstart 1.3 rev 34.5
(A500/A1000/A2000). A different complete 256 KiB image appears as
**Unrecognized / custom**. **Supported (PAL A500 boot)** means the image
matches the SHA-256 digest of the ROM used to boot the original `cross1`
disk on the PAL A500 OCS configuration with 512 KiB of Chip RAM and
512 KiB of Slow RAM. Any other image shows **Emulator support unverified**.
Other configurations and guest programs require their own checks.
[Recorded boot](../DIARY.md#16-native-kickstart-and-disk-program-execution) · [Kickstart manifest](../tests/kickstarts/manifest.json)

**Add Kickstart** makes a Library copy. If the name is already in use, rename
the source file and try again.

To remove an image, change any saved profiles and unsaved edits that use
it, then open **Manage Kickstarts**. Choose **Delete Kickstart** for the
entry and confirm. This removes the managed copy. Keep the original file if
a save still needs that exact firmware.

## Choose a library directory in the native app

In the native app, choose **Configurations**. Finish or discard any profile
edits before switching directories. Under **Application settings**, select
**Choose library directory...**, choose an accessible folder, then select **Save**.
When the library opens, profile controls such as **Create configuration** appear.
Choose **Keep current directory** before saving to cancel the directory change.

The next launch uses the profiles in the selected library. The current
game keeps its original library, disks and saves. To transfer a library
to another installation, copy the complete folder and select it there.

To remove a profile, save your edits and choose **Delete configuration**.
If games use that profile and it is the library's only one, choose
**Cancel deletion**. Create and save another profile, then select the original
profile and choose **Delete configuration** again. If the dialog lists games
that use the profile, choose a **Replacement configuration** with the drives
those games use at startup. Select **Confirm deletion**.
If an update fails, the old profile stays available. Reopen the deletion
dialog to check which games still use it.

## Set up input bindings

Choose a device under **Amiga port 1** or **Amiga port 2**. For **Joystick**,
select a keyboard preset or a connected controller. In **Reusable joystick
mappings**, record the keys, buttons or axes to use. Select an available
connection if your controller is no longer listed. Release held controls
after reconnecting or returning focus before pressing them again.

- To change a binding, select it and press the new key or move the requested control. **Cancel recording** keeps the current assignment.
- Under **Emulator shortcuts**, assign **Pause / Resume**, quick actions or a mouse release key. The middle mouse button also releases capture. In native Game, use a key other than `Escape` for the extra release binding. The native app reserves `F12` for switching views.
- Open **Controller shortcuts** to assign an emulator action to a controller button. Select the controller before adding a shortcut.
- Open **Amiga keyboard remapping**, choose an **Amiga key**, then select **Add key override** and press an unused host key. Use **Remove override** to restore the usual mapping.

If a keyboard joystick uses the arrows, change its bindings or select
another port source to free the arrows for the Amiga keyboard. Choose
**Keypad (** or **Keypad )** as a destination for either Amiga keypad
parenthesis. You can use the host **Menu** key if your system delivers it.
Choose **Save** to apply the bindings.

<!-- native-only-end -->

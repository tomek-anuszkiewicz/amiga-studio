# Right Arrow in the Windows Player

Run this case from the repository root in an unlocked interactive Windows
session. Close all Amiga Studio and Player instances first. Leave the desktop
available to the driver until the test exits. It opens one Player window, uses
the Library and configuration controls, and holds Right Arrow while reading
the visible game picture.

The Python driver uses Pillow and pywinauto. Install them for the verifier's
Python interpreter or make them available through an existing dependency
directory.

```powershell
python -m pip install --target .agent/tmp/e2e/python Pillow pywinauto
$env:PYTHONPATH = (Resolve-Path .agent/tmp/e2e/python).Path
python tools/verify/verify.py test e2e run case NATIVE-INPUT-01
```

The driver makes its own copy of the bundled Disk Patrol Library. It moves the
ordinary Player settings aside for the duration of the test, then checks that
they match their initial state after the Player closes. The printed evidence
directory contains cropped game images, observed ship body coordinates relative
to the crop, and cleanup results. The case uses ordinary 1× playback and a
fixed 1× image scale. The idle captures show changing scenery and a stationary
orange ship body. A further capture shows the body to the right on the same row
while the key is held.

If an interrupted run leaves a settings guard, the next run stops. Keep the
Player closed while recovering the settings. In the Windows Roaming AppData
folder, inspect `amiga-studio/native-input-01-settings`. If it contains
`original-data`, preserve any test-created `amiga-studio/data` separately and
move `original-data` back to `amiga-studio/data`. Resolve the interrupted run
before removing the guard and retrying.

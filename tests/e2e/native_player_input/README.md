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

The driver gives the Player a temporary settings directory with
`--profile-dir` and creates a separate copy of the bundled Disk Patrol Library.
It selects that copy through **Configurations** and checks that the choice
was saved in the temporary profile. The driver checks the ordinary settings
for changes and removes its temporary files after closing the Player. If an
interrupted run leaves the Player open, close it before retrying. Each run
creates a fresh profile and Library.

The printed evidence directory contains cropped game images, observed ship
body coordinates relative to the crop, and cleanup results. The case uses
ordinary 1× playback and a fixed 1× image scale. The idle captures show changing
scenery and a stationary orange ship body. A further capture shows the body to
the right on the same row while the key is held.

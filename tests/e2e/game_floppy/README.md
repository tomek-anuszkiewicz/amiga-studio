# Game floppy writes in one frame

`GAME-FLOPPY-01` opens a synthetic PAL game with writable Extended ADFs in
DF0 and DF1. The guest brings both drives up to speed, writes different raw
data to each, and keeps running. The test verifies both writes close in one
non-interlaced field and enter the worker's event mailbox in that field under
the original mounts.

The host can finish saving later. The native case reads both mounted files
while the game runs. The Chromium case reads both committed IndexedDB records
in a fresh browser profile and checks their first revisions and base digests.
Each case projects the guest's authored pulses onto the original raw tracks
using the observed gate angles and compares the complete saved images.

```powershell
python tools/verify/verify.py test e2e run case native-game-floppy-01
python tools/verify/verify.py test e2e run case browser-game-floppy-01
```

The native case retains field, settlement and image evidence under
`.agent/tmp/e2e/`. On failure the browser case retains field and storage
evidence with the browser diagnostics under `.agent/tmp/`.

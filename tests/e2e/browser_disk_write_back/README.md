# Browser disk writes and local saves

`disk-write-back` builds isolated Library packages and opens each in visible
Chromium. It exercises protected and writable guest recordings, holds and
aborts real IndexedDB transactions and reopens the corresponding profile to
check complete committed ADF images. The progress case opens the packaged
Library after restarting the browser and restores the previous quick slot.

```powershell
python tools/verify/verify.py test e2e run case disk-write-back
```

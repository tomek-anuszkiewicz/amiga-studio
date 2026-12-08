# Browser disk writes and local saves

`disk-write-back` opens Player packages built from test ROM and disk inputs
in visible Chromium. The packages enable machine state observation. Protected
and writable guest recordings go through the normal disk and IndexedDB
persistence paths. The suite holds and aborts real transactions and reopens
the corresponding profile to check complete committed ADF images. The progress
case opens the packaged Library after restarting the browser and restores the
previous quick slot. The suite also checks the production demo separately.

```powershell
python tools/verify/verify.py test e2e run case disk-write-back
```

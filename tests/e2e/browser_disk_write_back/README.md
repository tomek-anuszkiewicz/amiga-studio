# Browser disk writes and local saves

`disk-write-back` launches visible Chromium against the observation build.
The case imports archive media, checks sectors read by the guest, writes to
ADFs and reads them again. It checks local Quick Save and Quick Load with both
ordinary inputs and retained browser file handles.

```powershell
python tools/verify/verify.py test e2e run case disk-write-back
```

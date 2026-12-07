# Browser machine worker

`worker-runtime` launches visible Chromium and checks that the browser Player
starts its machine worker and continues scheduling while GUI frames are held.
The suite checks production startup and uses the observation distribution for
selected worker diagnostics.

```powershell
python tools/verify/verify.py test e2e run case worker-runtime
```

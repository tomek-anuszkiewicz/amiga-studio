# Browser machine worker

`worker-runtime` launches visible Chromium and checks that the browser Player
starts its machine worker and continues scheduling while GUI frames are held.
The suite checks startup, idle scheduling, local progress and terminal failure
in the production Player. It generates native Library fixtures and compiles
them into the browser distributions. The video fixture runs in a release
package. The input fixture uses the browser observation feature to read guest
registers and controls from the worker.

```powershell
python tools/verify/verify.py test e2e run case worker-runtime
```

After the standard Web build, run the script directly with `--rust-failure`
for the separate Rust panic case. The script reports when that case was not
selected.

```powershell
python tests/e2e/browser_worker_runtime/test_worker_runtime.py --visible --rust-failure
```

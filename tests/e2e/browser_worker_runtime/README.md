# Browser machine worker

`worker-runtime` launches visible Chromium and checks that the browser Player
starts its machine worker and continues scheduling while GUI frames are held.
The suite checks startup, idle scheduling, local progress and terminal failure
in the production Player. It generates native Library fixtures and compiles
them into the browser distributions. The suite uses a release package for
preference checks. The browser observation feature lets the input checks read
guest registers and controls. The video checks use it to hold execution at
known fields and verify picture selection, drive activity and the stopped
picture request against the displayed pixels.

```powershell
python tools/verify/verify.py test e2e run case worker-runtime
```

The Help checks open all three guides offline in wide and compact layouts.
After a local production build, use the existing report option to keep the
canvas captures beside the JSON report. Check the guide title and visible
instructions in the files ending in `-offline.png`.

```powershell
python tests/e2e/browser_worker_runtime/test_worker_runtime.py --visible --dist .agent/tmp/web-dist --output .agent/tmp/worker-report.json
```

The captures are in `.agent/tmp/worker-report-help`.

After the standard Web build, run the script directly with `--rust-failure`
to include a fault inside Rust emulation. The test starts a game in the
observation package and triggers the fault during machine execution. It checks
that the original diagnostic reaches the page, the worker reports one failure
and terminates once, and the application starts no replacement worker. The
ordinary suite exercises a JavaScript fault and reports the Rust case as
unverified when the option is omitted.

```powershell
python tests/e2e/browser_worker_runtime/test_worker_runtime.py --visible --rust-failure
```

# End-to-end application cases

Run these cases from the repository root. Native cases open the Windows MSVC
release, and browser cases open Chromium. Verify runs the cases sequentially so
each native window or browser can receive its own test input. On other hosts,
Verify skips the native cases in a group run and rejects an exact native case.

```powershell
python tools/verify/verify.py test e2e inventory
python tools/verify/verify.py test e2e run --group native
python tools/verify/verify.py test e2e run --group browser
python tools/verify/verify.py test e2e run case EXT-06
```

| ID | Host | Workflow |
| --- | --- | --- |
| `APP-01` | Windows MSVC | [Workbench](workbench/README.md) checks write protection, file copying and readback after restart. |
| `APP-02` | Windows MSVC | [X-Copy](xcopy/README.md) runs DOSCOPY with Verify and compares both mounted ADFs. |
| `EXT-06` | Windows MSVC | [Vigilante](vigilante/README.md) compares the title image and both complete RAM banks at one pause. |
| `NATIVE-INPUT-01` | Windows MSVC | [Player Right Arrow](native_player_input/README.md) checks Disk Patrol movement from desktop input. |
| `native-library-quicksave` | Windows MSVC | [Quick Save](native_quicksave/README.md) restores CPU and RAM after starting from the Library. |
| `native-diagnostic-quicksave` | Windows MSVC | [Quick Save](native_quicksave/README.md) restores CPU and RAM in a diagnostic session. |
| `native-game-floppy-01` | Windows MSVC | [Game floppy writes](game_floppy/README.md) checks two same-frame recordings in the mounted files while the game runs. |
| `disk-write-back` | Browser | [Chromium disk and save workflows](browser_disk_write_back/README.md) check guest writes, reopened ADFs and local restore. |
| `worker-runtime` | Browser | [Chromium machine worker](browser_worker_runtime/README.md) checks startup and scheduling. |
| `browser-game-floppy-01` | Browser | [Game floppy writes](game_floppy/README.md) checks the same two recordings in committed IndexedDB images. |

## Native inputs and evidence

Workbench, X-Copy and Vigilante use the private files listed in
[the ROM manifest](../kickstarts/manifest.json) and
[the ADF manifest](../apps/manifest.json). Each case verifies the required
files before boot and opens only copies under `.agent/tmp/e2e/`. The synthetic
Quick Save cases generate their own inputs in the same directory.

The floppy and Quick Save driver builds the app with `native-app-tests`. That feature gives
Python an application-local connection to deliver input and read test evidence
from the running window and the machine owner. Each window uses its own
settings file. The Right Arrow case builds the ordinary Player and uses the
interactive Windows desktop for input and capture. The native build helper
uses ordinary release settings with link-time optimization and profile-guided
optimization off. Its build record identifies the executable and build settings.
Browser tests build the production and observation distributions before
starting Chromium. See the [verification guide](../../tools/verify/README.md#completion-verification)
for the milestone selection and prerequisites.

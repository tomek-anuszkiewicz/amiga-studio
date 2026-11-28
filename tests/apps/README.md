# Windows desktop floppy application tests

These tests boot Workbench 1.3 and X-Copy v1.2 through the native desktop
player with Kickstart 1.3.

- APP-01 Workbench exercises a protected copy attempt, a writable recursive
  copy, and a fresh process that reads the copied text.
- APP-02 X-Copy uses DOSCOPY with Verify to copy both sides of cylinders 00–79
  from protected DF1 to writable DF2. The source is a standard 880 KiB ADF
  with deterministic data in all 1,760 sectors and no AmigaDOS filesystem
  (NDOS). The guest must show 80 green zeroes per side.

## Set up the run

Supply the matching private files from your collection in this checkout.

- `tests/kickstarts/kickstart-1.3.rom`
- `tests/apps/workbench-1.3.adf`
- `tests/apps/x-copy-1.2-19881001.adf`

Before each case boots, the helper checks the ROM and disk images against
the sizes and SHA-256 hashes in their manifests. The private files are ignored
by Git. Each case boots from checked copies of the ROM and boot disk and keeps
its own profile and output directory. [Kickstart manifest](../kickstarts/manifest.json) · [Disk image manifest](manifest.json)

From the repository root in PowerShell, install the pinned version of
`amitools` into a local dependency directory if needed. Workbench uses it to
create Original File System (OFS) disks and extract files with `xdftool`.

```powershell
python -m pip install --target .agent/tmp/desktop-floppy-apps/python amitools==0.9.1
$env:PYTHONPATH = (Resolve-Path .agent/tmp/desktop-floppy-apps/python).Path
```

Set `AMIGA_DESKTOP_APP_PYTHON` to the intended Python executable if the test
should use an interpreter other than `python` from `PATH`.

## Run on Windows

Run each case headlessly with the native player. The harness activates
**Add Kickstart** and supplies the selected ROM path without opening the
Windows file picker. Workbench boots first, then the harness inserts the
data disks one at a time and waits for the corresponding volume icons.

```powershell
cargo test --release --locked -p gui --features desktop-app-tests --test test_desktop_floppy_apps -- --ignored --nocapture --exact workbench
cargo test --release --locked -p gui --features desktop-app-tests --test test_desktop_floppy_apps -- --ignored --nocapture --exact xcopy_ndos
```

The Windows milestone runs `workbench` and `xcopy_ndos` individually in release
mode after the workspace public function scan and full SingleStepTests.
[Milestone verification](../../tools/verification/README.md#completion-verification)

## Inspect the evidence

The tests print the case directory under `.agent/tmp/desktop-floppy-apps/`,
the result and the elapsed time. The directory keeps the summary in `case.txt`
and the fixture diagnostics in `prepare.txt`. The phase logs name each
observed guest action and its outcome. If a case fails after producing any
guest video, look for the phase's `*-failure.png`.
`prepare.txt` records the verified input and before-copy disk digests. The
Workbench source contains `known.txt`, a 65,537-byte `payload.bin` and
`nested/note.txt`. The X-Copy DOSCOPY preparation checks that the destination
starts out different from the source in every sector.

The Workbench protected-attempt report compares both mounted ADFs with
their original copies. The writable-copy report checks the source again
and records the `xdftool` extraction of the mounted destination as it
existed before the player ejected the disk or exited. The helper compares
each extracted file with the Windows original saved under `expected/`
before the guest started. After X-Copy reports completion, the DOSCOPY case
compares the entire 901,120-byte destination and the mounted source
individually against the original source file. A byte mismatch reports its
offset, the expected and observed values, and the zero-based sector,
cylinder, side and sector within the track. On a guest error, the case
saves the last frame with the status message or track code.

To repeat a disk comparison on saved evidence, run
`python tests/apps/media.py verify CASE DIR`, with `workbench` or `xcopy-ndos`
as `CASE` and the case directory as `DIR`. Add `--protected` to check a
Workbench destination saved immediately after the protected attempt.

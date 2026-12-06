# Windows floppy application tests

The Windows milestone runs three cases with Kickstart 1.3. The first two
boot from the desktop Game Library.

- APP-01 Workbench attempts to copy files to a write-protected disk, then copies
  files and subdirectories to a writable disk. A fresh player process reads the
  copied text.
- APP-02 X-Copy uses DOSCOPY with Verify to copy both sides of cylinders 00–79
  from protected DF1 to writable DF2. The source is a standard 880 KiB ADF
  with deterministic data in all 1,760 sectors and no AmigaDOS filesystem
  (NDOS). The guest must show 80 green zeroes per side.
- EXT-06 uses the [Vigilante native regression](vigilante-reference.md) to
  cold-boot the game from an Extended ADF. The test compares SHA-256 digests of
  disk DMA writes and physical RAM against the approved native baseline. It
  also compares the emulator's title framebuffer pixel by pixel, captured
  eight completed fields after the final game disk read.

## Set up the run

Supply the matching private files from your collection in this checkout.

- `tests/kickstarts/kickstart-1.3.rom`
- `tests/apps/workbench-1.3.adf`
- `tests/apps/x-copy-1.2-19881001.adf`
- `tests/apps/vigilante.adf`

Before each case boots, the helper checks file sizes and SHA-256 hashes against
the [Kickstart manifest](../kickstarts/manifest.json) and
[disk image manifest](manifest.json). Git ignores the private files. Each case
boots from checked copies of the ROM and boot disk and keeps its own output
directory. The [Vigilante prerequisites](vigilante-reference.md#run-the-regression)
also include the approved read-only baseline.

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

All three commands run without opening windows. For Workbench and X-Copy,
the native player harness opens a temporary library and uses **Add Kickstart**
and **Add game**. It supplies paths to the import actions without opening the
Windows picker, saves the named configuration and starts the game from its
Library entry. Each game boots its managed ADF in DF0. X-Copy also starts with
the source and destination inserted. After Workbench boots, the harness inserts
the game's data disks one at a time and waits for their volume icons. The
fresh Workbench process reopens the same saved game and mounts the destination
that the first process wrote.

```powershell
python tools/verify/verify.py test desktop APP-01
python tools/verify/verify.py test desktop APP-02
python tools/verify/verify.py test desktop EXT-06
```

[Windows milestone verification](../../tools/verify/README.md#completion-verification)
runs the three cases in the order above after the workspace public function
scan and full SingleStepTests. Use `verify.py test desktop all` to run the same
three cases together.

## Inspect the run results

Vigilante prints the cold-boot time and the location of its
[digest report and title image](vigilante-reference.md#run-the-regression).

Workbench and X-Copy print the case directory under `.agent/tmp/desktop-floppy-apps/`,
the result and the elapsed time. The directory keeps the summary in `case.txt`
and the fixture diagnostics in `prepare.txt`. The phase logs name each
observed guest action and its outcome. If a case fails after producing any
guest video, look for the phase's `*-failure.png`.
`prepare.txt` records the verified input and before-copy disk digests. The
Workbench source contains `known.txt`, a 65,537-byte `payload.bin` and
`nested/note.txt`. The X-Copy DOSCOPY preparation checks that the destination
starts out different from the source in every sector.

The library lives under `library/CASE/` in the case directory. The helper
checks the import sources separately from the disks under the game's
`disks/` directory. The Workbench protected-attempt report compares both
mounted ADFs with their original bytes. The writable-copy report checks the
managed source again
and records the `xdftool` extraction of the mounted destination as it
existed before the player ejected the disk or exited. The helper compares
each extracted file with the Windows original saved under `expected/`
before the guest started. After X-Copy reports completion, the DOSCOPY case
compares the entire 901,120-byte destination and the mounted source
individually against the original source file. A byte mismatch reports its
offset, the expected and observed values, and the zero-based sector,
cylinder, side and sector within the track. On a guest error, the case
saves the last frame with the status message or track code.

To repeat a disk comparison using the saved case files, run
`python tests/apps/media.py verify CASE DIR`, with `workbench` or `xcopy-ndos`
as `CASE` and the case directory as `DIR`. Add `--protected`
to check a Workbench destination saved immediately after the protected
attempt. The comparison checks the files present when you invoke it.

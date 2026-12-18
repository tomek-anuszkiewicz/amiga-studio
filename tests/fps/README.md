# FPS benchmarks

Run these commands from the repository root.

```powershell
python tools/verify/verify.py bench fps inventory
python tools/verify/verify.py bench fps inventory suite mixed-load
python tools/verify/verify.py bench fps measure case MX-FPS-03
python tools/verify/verify.py bench fps check case FL-FPS-13
python tools/verify/verify.py bench fps check suite floppy group game --platform browser
python tools/verify/verify.py bench fps compare .agent/tmp/fps/run-EXAMPLE
```

A case ID selects its workload, group and platform. To select a set of
cases, combine a suite, group and platform as needed. Omit a filter to
include every registered case in that category. Add `--plan` to preview a
selection. Browser cases compile the workload to WebAssembly.

Engine cases load the guest program directly and run emulation without a GUI
or a speed cap. Browser Engine runs in a headless Chromium worker. Game cases
boot the workload disk through the application and measure at 4× speed.
Native Game boots from the Library. Browser Game boots a game package in a
fresh Chromium profile. All six Game cases open ordinary windows without
taking focus.

The three drive-state scenarios run in Engine on both platforms without
sector transfers. A dash marks an unavailable variant.

| Scenario | What the emulated Amiga does | Engine Native | Game Native | Engine Browser | Game Browser |
| --- | --- | --- | --- | --- | --- |
| Mixed Load | Runs CPU and Chip RAM operations while the display and audio DMA engines are active. | `MX-FPS-01` | `MX-FPS-02` | `MX-FPS-03` | `MX-FPS-04` |
| Floppy read | Alternates reads of two known sectors and compares the decoded bytes with the expected contents. | `FL-FPS-01` | `FL-FPS-02` | `FL-FPS-03` | `FL-FPS-04` |
| Floppy write | Compares the outgoing bytes with the expected contents before encoding and writing the scratch sector. | `FL-FPS-05` | `FL-FPS-06` | `FL-FPS-07` | `FL-FPS-08` |
| Disk inserted, motor stopped | Keeps the disk inserted with the motor off, READY inactive and the spindle stationary. | `FL-FPS-09` | — | `FL-FPS-10` | — |
| Disk inserted, motor spinning | Spins the inserted disk with READY active and the spindle angle advancing. | `FL-FPS-11` | — | `FL-FPS-12` | — |
| Disk ejected, motor spinning | After READY becomes active, the benchmark ejects the disk. The empty drive keeps turning with READY inactive and both INDEX and READ DATA high. | `FL-FPS-13` | — | `FL-FPS-14` | — |

`MX-FPS-03` checks that the browser engine performs the same guest work as
`MX-FPS-01` after 120 fields. For Floppy write, both Engine cases verify the
updated disk image in memory. Native Game verifies the managed ADF in the
Library, and Browser Game verifies the ADF saved in IndexedDB.

After preparing the benchmarks, the `commit` profile runs all 18 cases one
at a time. It follows the table from top to bottom, reading each row from
left to right and skipping dashes. The `milestone` profile ends with browser
integration.

## Source layout

Each suite keeps its native engine entry point in `benchmark/native/` and its
WebAssembly entry point, Trunk page and worker in `benchmark/browser/`.
Both entry points use the shared code directly in `benchmark/`. Each suite's
`fixtures/` directory holds its assembly sources, binaries, ADF images and
ADF builder.

The [GUI runner](runners/gui/session.rs) checks the Game launch, speed and
display settings, and publishes results. Each native launch imports its
own managed DF0 disk into a temporary Library. Each browser Game case builds
its own package from a temporary Library and starts the production Player
in a fresh Chromium profile. The
[Mixed Load FPS window code](mixed_load_fps/window.rs) confirms guest boot and progress,
then measures completed fields. The [floppy window code](floppy_fps/window.rs)
uses the [engine's sampler](floppy_fps/benchmark/sample.rs) and checks that normal
disk writes finish. The [GUI runner tests](runners/gui/tests/test_game_fps.rs)
exercise machine owner observations and pause conditions. The
[direct loader](runners/direct_load.rs) starts the guest programs in both engine
suites.

## Prepare the host

- For native cases, use the Windows MSVC toolchain. The verifier builds the
  engine examples and builds the
  native Game executable with the `fps-benchmark` feature.
  [Engine examples](../../crates/machine_loop/Cargo.toml)
- For browser cases, install the nightly Rust toolchain, Trunk, Playwright and a Chromium
  browser. The verifier uses `tools/web.py build` for the served distributions.
  Engine cases select a benchmark page and example. Game cases select a Library
  game and add `--features fps-benchmark`. The build receipt and the served Wasm
  identify the ROM, ADF and compiled module used for the case.
  The local server supplies the cross-origin isolation headers required by
  workers. See the [browser build setup](../../.agents/references/developer-setup.md#webassembly-browser-canvas-trunk).
- Game needs an authorized 256 KiB Kickstart 1.3 ROM at
  `tests/kickstarts/kickstart-1.3.rom`. The verifier checks size and SHA-256
  against the [ROM manifest](../kickstarts/manifest.json) before starting Game.
  The engine cases load the guest programs directly and need no ROM.

Set `AMIGA_FPS_BROWSER_EXECUTABLE` to use a specific Chromium, Chrome or Edge
executable. The default is Playwright Chromium with a Google Chrome fallback.

```powershell
$env:AMIGA_FPS_BROWSER_EXECUTABLE = '<path to a Chromium executable>'
```

On Windows, the verifier places the Game window behind other applications.
Setup and sampling allow the window to start without focus and to lose focus.
The launch uses no synthetic gesture, mouse capture or prompt to intervene.
The browser Game test instance uses
`--disable-backgrounding-occluded-windows` to disable Chromium's policy
for reducing activity in covered windows.

Keep the tested viewport and scale stable where the case checks them. Real
input delivered to the Game window during observation can interrupt the run.
In native Game, the first observed cursor position and repeated positions
allow the run to continue. Floppy Game writes require writable DF0. Browser
Floppy Game uses the Player's IndexedDB disk storage.

## Read the peak FPS report

Each case keeps its existing warmup and then records one continuous
24-second observation. The engine or Game machine owner timestamps each
completed emulated field before presentation. For each boundary, the verifier
uses the first one at least one second later. It compares the largest
field count divided by elapsed time across those windows. The report retains
the winning endpoints and all boundary timestamps. The field that first
reaches or crosses 24 seconds completes the observation. An endpoint after
24 seconds contributes to workload checks and falls outside the peak search.

Read the raw trace and workload evidence together with the verdict. The two
Mixed Load engines compare guest state after the same 120 fields. Their final
field counts may differ. The Floppy transfer cases verify progress and zero
faults in each half. The idle cases check drive conditions at both boundaries.
Game at 190 FPS or higher fails. Browser Game logs whether a normal autosave
was active during timing and whether an autosave committed before reporting.
After the write case pauses between guest
writes and receives the storage result, the verifier closes the Game page
and independently reopens IndexedDB. It compares the entire stored ADF with
the expected scratch-sector update. In the read case it checks that the
database has no changed disk record and compares the entire packaged ADF
with the original.

`measure` records the inputs and raw trace for a reference proposal. `check`
requires an approved reference with the same protocol, workload, release
settings and launch environment. It applies the inclusive ±5% band in fields
per second. `compare` requires saved observations with the same inputs as
the case it prepares. It calculates the peak again using the same acceptance
checks.

Ordinary Engine and Game builds use LTO and PGO off on Native and Browser.
Each reference row records the build settings that a measurement must match.
The report identifies the executable or Wasm, the lockfile and the effective
build settings. A local override or missing build evidence leaves the
comparison unverified.

Each command writes a new `fps.json` in a unique directory under
`.agent/tmp/fps/`. Pass `--results-dir DIR` to `measure` or `check` to put the
run under `DIR/fps/`. The report records the source revision, build and input
digests, raw observations, winning window and verdict. The packaged Game
distributions contain the authorized ROM. Keep those artifacts local when
sharing FPS reports. The browser Mixed
Load engine uses one native observation to confirm equivalent guest work
at the same field count. When the native case is outside the selection, its
trace appears with the browser result as supporting evidence. The browser
retains its approved Wasm timing reference. A change to the supporting native
build invalidates its saved evidence and requires the guest-work comparison
to run again.

The approved Game references record windowed Library or package boot at 4×.
Use `measure` to retain the observed peak and workload evidence. Use `check`
to compare a new run with the reference. If the run's launch conditions differ
from the reference, `check` reports `unverified`. The `compare` command also
requires the saved observations to match the prepared case inputs.
An unavailable prerequisite also leaves the case `unverified`. A failed
workload check or out-of-band rate fails the case. Later independent cases
still run.
An explicit interruption stops the run and its completed results remain
in the report.

Each reference file contains the approved native and browser rates, with the
settings that apply to each case.
[Mixed Load FPS reference](../../benchmarks/mixed_load_fps_reference.json) ·
[Floppy FPS reference](../../benchmarks/floppy_fps_reference.json)

## Rebuild the guest fixtures

Install the assembler from the [pinned manifest](../../tools/bootstrap/assembler-manifest.json).
Build the six binaries and three disk images into temporary directories.

```powershell
./tools/bootstrap/bootstrap.ps1 -Assembler
$assembler = 'tools/m68k-asm/x86_64-pc-windows-msvc/m68k-asm.exe'
$mixed = 'tests/fps/mixed_load_fps/fixtures'
$floppy = 'tests/fps/floppy_fps/fixtures'
$out = '.agent/tmp/fps-rebuilt'
New-Item -ItemType Directory -Force -Path "$out/mixed_load_fps" | Out-Null
& $assembler "$mixed/program.as" --origin 0x1000 -o "$out/mixed_load_fps/program.bin"
python "$mixed/build_adf.py" --assembler $assembler --output "$out/mixed_load_fps/mixed_load_fps.adf"
python "$floppy/build_adf.py" --assembler $assembler --output-directory "$out/floppy"
Get-ChildItem -LiteralPath "$out/mixed_load_fps" -File | ForEach-Object {
    Get-FileHash -LiteralPath $_.FullName, (Join-Path $mixed $_.Name)
}
Get-ChildItem -LiteralPath "$out/floppy" -File | ForEach-Object {
    Get-FileHash -LiteralPath $_.FullName, (Join-Path $floppy $_.Name)
}
```

Each rebuilt hash should match its checked-in counterpart. The Mixed Load FPS
builder packages the checked-in payload, so compare the reassembled payload
separately. The floppy builder embeds the named transfer program in its
corresponding ADF. Both floppy ADFs share the same boot block and checksum
and keep the known fixture sectors outside the program slot.

See the [Mixed Load FPS workload and native diagnostic](mixed_load_fps/README.md)
and [floppy evidence and report fields](floppy_fps/README.md).

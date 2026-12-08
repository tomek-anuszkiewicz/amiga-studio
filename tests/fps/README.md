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

| Case | Group | Platform | Workload |
| --- | --- | --- | --- |
| MX-FPS-01 | Engine | Native | Run Mixed Load in the uncapped machine loop. |
| MX-FPS-02 | Game | Native | Boot Mixed Load from the native Library and measure Game at 4×. |
| MX-FPS-03 | Engine | Browser | Run Mixed Load in a headless Chromium worker and check equivalent guest work against MX-FPS-01. |
| MX-FPS-04 | Game | Browser | Boot Mixed Load in browser Game at 4×. |
| FL-FPS-01 | Engine | Native | Alternate reads of two known sectors and compare each decoded sector in the guest. |
| FL-FPS-02 | Game | Native | Boot the read workload from the native Library and measure fullscreen Game at 4×. |
| FL-FPS-03 | Engine | Browser | Read the same sectors in a headless Chromium worker. |
| FL-FPS-04 | Game | Browser | Boot the read workload in a fresh fullscreen browser Game at 4×. |
| FL-FPS-05 | Engine | Native | Compare outgoing bytes in the guest, write a scratch sector and check the resulting image in memory. |
| FL-FPS-06 | Game | Native | Boot the write workload from the native Library, measure fullscreen Game at 4× and verify the managed ADF. |
| FL-FPS-07 | Engine | Browser | Write and check the scratch sector in a headless Chromium worker. |
| FL-FPS-08 | Game | Browser | Boot the write workload in a fresh fullscreen browser Game at 4×, then check the saved ADF. |
| FL-FPS-09 | Engine | Native | Keep a disk inserted with the motor off, READY inactive and the spindle stationary. |
| FL-FPS-10 | Engine | Browser | Keep an inserted disk stopped in a headless Chromium worker. |
| FL-FPS-11 | Engine | Native | Turn the inserted disk and confirm READY and advancing spindle angle. |
| FL-FPS-12 | Engine | Browser | Turn the inserted disk in a headless Chromium worker. |
| FL-FPS-13 | Engine | Native | Eject after READY. Confirm that the empty drive keeps turning with READY inactive and both INDEX and READ DATA high. |
| FL-FPS-14 | Engine | Browser | Turn the empty drive after ejecting the disk in a headless Chromium worker. |

The `commit` profile runs all 18 cases serially in the order shown after
preparing the selected benchmarks. The `milestone` profile ends with browser
integration.

## Source layout

Each suite keeps its native engine entry point in `benchmark/native/` and its
WebAssembly entry point, Trunk page and worker in `benchmark/browser/`.
Both entry points use the shared code directly in `benchmark/`. Each suite's
`fixtures/` directory holds its assembly sources, binaries, ADF images and
ADF builder.

The [GUI runner](runners/gui/session.rs) checks the Game launch, focus, speed
and display settings, and publishes results. Each native launch imports its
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

- Use Cargo for native release targets. The engine examples belong to
  [machine_loop](../../crates/machine_loop/Cargo.toml) and
  [save_state](../../crates/save_state/Cargo.toml). The native Game build is
  `cargo build --locked --release -p gui --bin amiga-studio --features fps-benchmark`.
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

Keep each Game window and browser tab in the foreground through setup and
sampling. Keep the viewport and scale stable throughout the run. Floppy Game
also needs fullscreen and writable DF0 at 4×. Browser Floppy Game uses the
Player's IndexedDB disk storage.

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
per second. `compare` validates the saved observations and calculates the peak
again using the same acceptance checks.

Each command writes a new `fps.json` in a unique directory under
`.agent/tmp/fps/`. Pass `--results-dir DIR` to `measure` or `check` to put the
run under `DIR/fps/`. The report records the source revision, build and input
digests, raw observations, winning window and verdict. The packaged Game
distributions contain the authorized ROM. Keep those artifacts local when
sharing FPS reports. The browser Mixed
Load engine uses one native observation to confirm equivalent guest work
at the same field count. When the native case is outside the selection, its
trace appears with the browser result as supporting evidence.

The approved native Game references record Library boot and the browser
Game references record package boot. The boot route and other comparison
inputs must match the reference. An incompatible reference or unavailable
prerequisite leaves the case `unverified`. A failed workload check or
out-of-band rate fails the case. Later independent cases still run.
An explicit interruption stops the run and its completed results remain
in the report.

The two reference files hold the approved peak values and their settings.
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

# FPS benchmarks

Run the verifier from the repository root. The `test fps` command
accepts the same selectors as `runner bench fps`.

```powershell
python tools/verify/verify.py runner bench fps mixed_load_fps all --platform all
python tools/verify/verify.py runner bench fps MX-FPS-03 engine
python tools/verify/verify.py runner bench fps FL-FPS-13 engine --platform native
python tools/verify/verify.py runner bench fps floppy_fps all --platform browser
python tools/verify/verify.py runner bench fps floppy_fps game --platform browser
python tools/verify/verify.py runner bench fps FL-FPS-08 game
python tools/verify/verify.py runner bench fps all all --platform all
```

Select a suite or case ID, then select `engine`, `game` or `all` as the group.
A case ID selects one platform. Use its group or `all` and omit the platform
or pass its platform or `--platform all`. An opposing group or platform fails
selection. The `floppy_fps` suite defaults to the seven native cases.
`mixed_load_fps` and the `all` suite default to both platforms.
Add `--plan` to preview the cases. The `browser` platform runs WebAssembly
built for `wasm32`.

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

Both forms of \`commit\` prepare and run all 18 cases in the order shown
after their other verification checks pass. Use \`runner bench final-performance\`
for a separate calibration run, or append \`case ID\` to calibrate one case.
Milestone ends with browser integration.

## Source layout

Each suite keeps its native engine entry point in `benchmark/native/` and its
WebAssembly entry point, Trunk page and worker in `benchmark/browser/`.
Both entry points use the shared code directly in `benchmark/`. Each suite's
`fixtures/` directory holds its assembly sources, binaries, ADF images and
ADF builder.

The [GUI runner](runners/gui/session.rs) starts Game in the native app and browser,
checks focus, speed and display settings, and publishes results. Each native
launch imports its own managed DF0 disk into a temporary Library. Browser
Game uses Manual setup. The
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
  It sets `TRUNK_BUILD_FEATURES=fps-benchmark` when building browser Game.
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
also needs fullscreen and writable DF0 at 4×. In
Chromium, use a visible window, a disposable external ADF and a writable file
handle. Browser Game must finish saving through that handle before the
verifier can reopen the external file and check it.

## Read final performance results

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
Game at 190 FPS or higher fails. Browser Game writes must complete through the
application's file handle before the verifier checks the scratch sector and
the surrounding bytes on disk.

Acceptance requires an approved reference matching the case's protocol,
workload, standard release settings and launch environment. The comparison
includes both ends of a 5% band in fields per second. Calibration records
measurements and evidence for a reference proposal. The existing suite
references apply to focused diagnostics.

The approved peak references for `MX-FPS-02`, `FL-FPS-02` and `FL-FPS-06`
describe Manual boot. The native runner now boots these cases from the
Library. The commit profile stops in preparation until the three cases have
approved references for Library boot.

## Read focused diagnostic results

The verifier runs selected cases serially and counts completed emulated fields
per actual host second. Mixed Load FPS engine runs three timed 120-field samples
from the same state after 32 warmup fields. Mixed Load FPS Game measures at least
ten seconds in each of three fresh sessions and compares the median. An
MX-FPS-03 selection runs the native engine to check equivalent guest work.
The native measurement appears as supporting evidence when MX-FPS-01 was not
selected.

For native Mixed Load Game (MX-FPS-02), the verifier starts up to six fresh Game
processes and keeps the first three valid samples, including slow ones. Give
Game steady foreground focus, then leave the mouse and keyboard alone until the
sample finishes. Game can request a replacement after an initial focus timeout,
a loss of focus or delivered input such as pointer movement. The result lists
each launch in order with its outcome and the observed event and stage for
interruptions. Independent failures such as a guest fault, changed display
settings or a missing result end the case immediately. An unexplained process
timeout records an unknown stage. Fewer than three valid samples after six
launches fail the case without a median. Use a separate `--results-dir` to
investigate a completed run and keep both reports.

Floppy cases settle for one second and sample for four seconds. In the
transfer cases, both completed fields and guest transfer counts must advance
in each half, with zero guest faults. The idle cases require advancing fields
and the stated drive conditions at both boundaries. The windowless write
checks that the guest completion count agrees with the number of recordings.
Both writes compare all 512 expected bytes in linear sector 21 and preserve
the image length and all other bytes. Native Game reopens the managed write
disk and verifies that the original input ADF is unchanged. Floppy Game
checks fullscreen, focus,
playback speed and the session through sampling. Any Game sample at 190 FPS
or higher fails its case before comparison.

Use `--results-dir DIR` to collect the reports and verifier logs under a
chosen directory. Suite-specific reports use `mixed-load-fps/` or
`floppy-fps/`. The shared runner writes under `fps/` and identifies each
result by case ID and platform. For example,
`MX-FPS-03 engine --platform browser` writes
`fps/mixed_load_fps-MX-FPS-03-browser.json`. Results record the sample counts,
elapsed time, FPS, compatible reference and verdict. Read the
reason and workload observations before interpreting a failed result.
A valid measurement with a missing or incompatible reference is
`unverified`. All selected rows must pass for the command to succeed.

For initial browser floppy calibration, run three independent, functionally
valid sessions per case at matched settings. Save the unrounded rates,
median, spread and raw observations. Record each approved median with its
case settings in `benchmarks/floppy_fps_browser_reference.json`, then run each
case again against its own reference. The inclusive tolerance is ±5%.
Compare the workload digests, boot and emulated machine settings, sampling,
standard release build and browser settings. The report can record a
fixed build target such as `wasm32-unknown-unknown`. A detected local compiler
or release build override makes a valid measurement `unverified`. The report
records whether an override was present.

For floppy Game, match the ROM, speed, graphics backend, scale and fullscreen
state. The runner checks viewport stability during measurement. The saved
[Mixed Load FPS references](../../benchmarks/mixed_load_fps_reference.json)
and [native floppy references](../../benchmarks/floppy_fps_reference.json)
provide the comparison points for their existing cases.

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

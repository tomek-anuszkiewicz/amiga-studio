# FPS benchmarks

Run the verifier from the repository root.

```powershell
python tools/verify/verify.py test fps mixed_load_fps all --platform all
python tools/verify/verify.py test fps FPS-02 engine
python tools/verify/verify.py test fps FD-FPS-05 engine --platform native
python tools/verify/verify.py test fps floppy_fps all --platform browser
python tools/verify/verify.py test fps floppy_fps game --platform browser
python tools/verify/verify.py test fps FD-FPS-07 game --platform all
python tools/verify/verify.py test fps all all --platform all
```

Select a suite or case ID, then select `engine`, `game` or `all` as the group.
An individual case must belong to the requested group. Use
`--platform native`, `--platform browser` or `--platform all` to filter by
platform. A case ID without a platform selects every platform defined for
that case. The `floppy_fps` suite defaults to `native`. `mixed_load_fps` and
the `all` suite selection default to all platforms. `all all --platform all`
selects 18 results. Add `--plan` to preview the selection.
The `browser` platform runs WebAssembly built for `wasm32`.

| Case | Group | Platforms | Workload |
| --- | --- | --- | --- |
| FPS-01 | Engine | Native | Run Mixed Load FPS in the uncapped machine loop. |
| FPS-02 | Engine | Browser | Run the same loop in a headless Chromium worker and check equivalent guest work. |
| FPS-03 | Game | Native | Boot Mixed Load FPS in desktop Game at 4×. |
| FPS-04 | Game | Browser | Boot Mixed Load FPS in browser Game at 4×. |
| FD-FPS-01 | Engine | Both | Alternate reads of two known sectors and compare each decoded sector in the guest. |
| FD-FPS-02 | Engine | Both | Compare outgoing bytes in the guest, write a scratch sector and check the resulting image in memory. |
| FD-FPS-03 | Engine | Both | Keep a disk inserted with the motor off, READY inactive and the spindle stationary. |
| FD-FPS-04 | Engine | Both | Turn the inserted disk and confirm READY and advancing spindle angle. |
| FD-FPS-05 | Engine | Both | Eject after READY. Confirm that the empty drive keeps turning with READY inactive and both INDEX and READ DATA high. |
| FD-FPS-06 | Game | Both | Boot the read workload in a fresh fullscreen Game at 4×. |
| FD-FPS-07 | Game | Both | Boot the write workload in a second fresh fullscreen Game at 4×, then check the saved ADF. |

The commit profile runs FPS-01/02 and native FD-FPS-01–05. The
milestone profile runs FPS-03/04 and native FD-FPS-06/07. Select
browser floppy cases explicitly to measure them.

## Source layout

Each suite keeps its native engine entry point in `benchmark/native/` and its
WebAssembly entry point, Trunk page and worker in `benchmark/browser/`.
Both entry points use the shared code directly in `benchmark/`. Each suite's
`fixtures/` directory holds its assembly sources, binaries, ADF images and
ADF builder.

The [GUI runner](runners/gui/session.rs) starts Game on desktop and browser,
checks focus, speed and display settings, and publishes results. The
[Mixed Load FPS window code](mixed_load_fps/window.rs) confirms guest boot and progress,
then measures completed fields. The [floppy window code](floppy/window.rs)
uses the [engine's sampler](floppy/benchmark/sample.rs) and checks that normal
disk writes finish. The [GUI runner tests](runners/gui/tests/test_game_fps.rs)
exercise machine owner observations and pause conditions. The
[direct loader](runners/direct_load.rs) starts the guest programs in both engine
suites.

## Prepare the host

- Use Cargo for native release targets. The engine examples belong to
  [machine_loop](../../crates/machine_loop/Cargo.toml) and
  [save_state](../../crates/save_state/Cargo.toml). The desktop Game build is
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

## Read the results

The verifier runs selected cases serially and counts completed emulated fields
per actual host second. Mixed Load FPS engine runs three timed 120-field samples
from the same state after 32 warmup fields. Mixed Load FPS Game measures at least
ten seconds in each of three fresh sessions and compares the median. An
individual browser engine selection can also run the native engine to check
equivalent guest work. The native comparison is supporting evidence.

For native Mixed Load Game (FPS-03), the verifier starts up to six fresh Game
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
the image length and all other bytes. Floppy Game checks fullscreen, focus,
playback speed and the session through sampling. Any Game sample at 190 FPS
or higher fails its case before comparison.

Use `--results-dir DIR` to collect the reports and verifier logs under a
chosen directory. Suite-specific reports use `mixed-load-fps/` or
`floppy-fps/`. The shared runner writes under `fps/` and identifies each
result by case ID and platform. For example,
`FPS-02 engine --platform browser` writes
`fps/mixed_load_fps-FPS-02-browser.json`. Results record the sample counts,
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
$floppy = 'tests/fps/floppy/fixtures'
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
and [floppy evidence and report fields](floppy/README.md).

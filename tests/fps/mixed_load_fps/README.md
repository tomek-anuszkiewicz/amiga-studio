# Mixed Load FPS

`program.bin` exercises the 68000, Chip RAM and the display and audio DMA
engines together. The application boots that same program from
[`mixed_load_fps.adf`](fixtures/mixed_load_fps.adf). The native benchmark loads the
program directly into Chip RAM and runs without firmware.

The 320 x 256 PAL display shows moving columns of colored sprite emblems over
scrolling bitplanes, with palette changes along the raster. The scene starts at
raster line 40, leaving 14 lines above and 15 below in the current non-interlaced
PAL image. Copper bars also cover the surrounding border. The Copper writes the
palette during horizontal blanking to keep each bar aligned. The native example
reports which parts of the machine are active and whether runs reproduce the same
state. Visual fidelity remains exploratory. Compare the output with a physical
Amiga to check hardware agreement and run the games themselves to check
compatibility.

## Run in the GUI

In the Windows desktop app, if you have not opened a game library yet, open
**Configurations**. Under **Application settings**, click **Choose library
directory...**, select a folder for the library and click **Save**.

Open **Configurations**, click **Add Kickstart** and choose a 256 KiB
Kickstart 1.3 ROM from your own collection. Select the added ROM in a PAL
profile with at least 512 KiB Chip RAM, then save the profile. Open **Library**,
choose **Add game**, import `mixed_load_fps.adf` and select it for the DF0
startup disk. Save the game and choose **Start game**. Kickstart reads the
disk before the guest initializes the display.
The moving sprites and scrolling background then run continuously. An NTSC
session clips the bottom.

The guest initializes its own stack and interrupt vectors and drives the
custom chips. In the GUI the scene runs without host input. The benchmark
adds synthetic connector events and drains digital audio.

To capture the guest image without starting the application or supplying
firmware, run the headless GUI inspector. It seeds a local session with the
raw program and captures the image after 64 fields.

```powershell
python tools/verify/verify.py runner gui -- --scenario mixed_load_fps --output .agent/tmp/mixed-load-fps/gui.png
```

## Measure or Inspect Activity

```powershell
cargo run --release -p machine_loop --example mixed_load_fps -- audit --output .agent/tmp/mixed-load-fps/audit
cargo run --locked --release -p machine_loop --example mixed_load_fps -- bench --output .agent/tmp/mixed-load-fps/bench
```

Use `--ntsc` for NTSC. Set the measurement interval with `--warmup N`, `--fields N`,
and `--series N`. The `--help` flag explains the defaults. Both modes start with
32 warmup fields by default. Audit then observes one series of 32 fields. Bench
measures three series of 120 fields. Both modes count fields when the Agnus
raster wraps, as in `step_frame`, and report the actual CCK count. Host repaints
are outside the field count.

Before each timed series, the runner restores the same complete state saved
after warmup.
During the series, it replays identical input events. All series must end in the
same complete machine state. The timer covers normal emulation, pixel generation,
deterministic input delivery, and draining digital audio after each line. Loading,
state capture and restore, comparison, reporting, and image export happen outside
the timer. The timing also excludes GUI work, texture conversion and upload,
pacing, speakers, and the detailed activity observer.

Select an output directory to receive JSON results and a final full-frame PPM
image. With no output directory, results go only to the console. When comparing
revisions, record the source changes, compiler and build settings, and executable
hash. Use the same workload, video standard, warmup, and field count. Compare guest
progress as well as elapsed time. An approved performance baseline and a timing
pass/fail threshold remain outside the scope of these runs.

Audit reports completed instructions, DMA owner selections, Blitter busy CCKs,
sprite output, collisions, keyboard edges, and nonzero stereo samples. The CPU
owner category includes unclaimed bus opportunities, so it cannot give an exact
count of CPU memory transfers. Guest counters track frame updates, computation
loops, blits started, keyboard bytes, and CIA and audio interrupts. Each repeated
blit start requires the previous blit to complete. To demonstrate activity, use
observed events or counters, since register enable bits alone are insufficient.

### Run the FPS regression cases

Use the [common FPS commands and host setup](../README.md) to run this suite
on the engine or Game. Each desktop sample starts a fresh Library game from
its managed copy of `mixed_load_fps.adf`. Browser Game receives the verified
boot media through private page routes and uses Manual setup. Both use the
normal Faster controls. The displayed game image continues to update at the
normal presentation rate.

The command reports the sample counts, elapsed times and rates, the median
FPS, reference FPS, signed percentage change and verdict.

- If you omit `--platform` from a suite command, the verifier saves a schema-2
  report under `.agent/tmp/mixed-load-fps/` or under `DIR/mixed-load-fps/` with
  `--results-dir DIR`. The report is `result.json` for all four cases,
  `engine.json` for the engine pair and `game.json` for the Game pair.
- Selecting a case ID, or adding `--platform` to a suite command, saves a
  schema-1 report under `.agent/tmp/fps/` or under `DIR/fps/` with
  `--results-dir DIR`. For example, `mixed_load_fps all --platform all`
  writes `mixed_load_fps-both.json`, and `MX-FPS-03 engine` writes
  `mixed_load_fps-MX-FPS-03-both.json`. The report stores each result under
  its case ID and platform. A group or individual case adds its selector to
  the filename. Selecting `--platform native` or `--platform browser` uses
  that platform in place of `both`.

With `--results-dir DIR` the verifier also writes command logs in
`DIR/verify/`. Game reports record the field counts at warmup start and
both timing boundaries. The command reads the
[approved reference](../../../benchmarks/mixed_load_fps_reference.json)
and succeeds when every selected case passes. If a reference is missing or
the recorded settings differ, the report retains the measured FPS and marks
the row `unverified`. Compare the case's `compatibility` settings in the
result with the reference to locate the mismatch. The current MX-FPS-02
reference describes a Manual boot. A valid measurement from the Library is
`unverified` against that reference.

The reference is a JSON object with `schema` set to `2` and `cases` keyed
by `MX-FPS-01` through `MX-FPS-04`. Each case records its approved
`reference_fps`, fractional `tolerance` (0.05 for 5%) and `compatibility`
settings from the result. These cover the workload, standard release build
and sampling settings. Browser cases record Chromium and Playwright versions,
the configured launch window size, headless mode and the fixed WebAssembly
build target. When the verifier detects a local compiler or release build
override, it records that fact, omits the value and marks an otherwise valid
measurement `unverified`.

Game compatibility includes the completed-field metric, 4× speed, boot mode,
ADF SHA-256 digest, graphics backend and scale. The runner checks that the
viewport stays stable through warmup and timing. Reports and references omit
actual display dimensions, adapter and driver names, and monitor refresh rate.
The comparison ignores historical monitor refresh and ROM digest values in
Mixed Load FPS references.

MX-FPS-03 and MX-FPS-04 record the generated WebAssembly module's SHA-256 digest
as `artifact_sha256` to identify the measured build. The verifier omits the
launcher's digest from new reports and ignores `web_pipeline_sha256` in
older schema-2 results and references when comparing either case.

The unrounded median passes from
`reference_fps × (1 − tolerance)`
through `reference_fps × (1 + tolerance)`, including both endpoints.

## Workload

- Five low-resolution bitplanes use a 64-byte row stride with fine/coarse scroll.
  Standard data fetch starts after sprite 7's DMA slots. An earlier wide-fetch
  pilot starved that sprite and was corrected in the guest program.
- Eight 96-line sprites move, overlap and collide with each other and playfields.
  The last pair uses attachment. All sprite streams are reloaded every field.
- Copper reloads display pointers and performs three palette writes during
  horizontal blanking on lines 26 through 311, covering the visible PAL border.
  An extra wait at the end of line 255 handles the vertical comparison wrap.
  Its transfers compete through ordinary arbitration.
- The Blitter repeatedly combines three source planes into the fifth plane with
  four-channel area operations. Normal Blitter priority allows CPU progress.
- CPU arithmetic, multiplication, rotating/XOR operations and Chip RAM stores
  continue between Blitter launches and interrupts. There is no STOP idle loop.
- Four audio DMA channels play fixed sample streams at different periods. The
  runner consumes digital samples each line without resampling or sound playback.
- CIA timers run, and guest handlers process VBlank, audio and CIA-A interrupts.
  Keyboard bytes travel through the modeled serial pins and guest acknowledgments.
- The host moves the mouse every 16 lines, changes joystick contacts/buttons at
  field boundaries and alternates a key press/release every eight fields.
  It delivers those events through device APIs without injecting JOY/SDR register
  values. Emulated coordinates alone determine when input arrives.
- Disk DMA remains disabled. Busy engines have internal phases when they work or
  wait, so the scene can exercise them while leaving some bus opportunities free.

## Rebuild the ADF

Follow the [common rebuild steps](../README.md#rebuild-the-guest-fixtures)
to reassemble the payload and build a temporary ADF.

The packager assembles [`boot.as`](fixtures/boot.as), writes the checksum across
the first two sectors and copies the 1,268-byte `program.bin` to disk offset
`$500`. It fills the rest of the 880 KiB image with zeroes. Kickstart gives
the boot block a trackdisk request. The boot block reads the next three
sectors into reserved Chip RAM at `$74000`, then turns off the DF0 motor
with `TD_MOTOR` and a zero `io_Length` on the same request. If either
request fails, the loader frees the reserved RAM and reports boot failure.
On success it returns a continuation. After Kickstart closes the device,
that continuation enters supervisor mode, copies the program to `$1000`
and jumps there. The disk contains the boot loader and the scene, with no
filesystem or firmware.
[Amiga floppy boot process](https://wiki.amigaos.net/wiki/Amiga_Floppy_Boot_Process_and_Physical_Layout) ·
[Trackdisk motor command](https://d0.se/autodocs/trackdisk.device/TD_MOTOR)

[`benchmark/host.rs`](benchmark/host.rs) supports both machine-loop benchmarks.
The scene stores state and counters at `$8000`, Copper data at `$10000`, planes
at `$20000..$33fff`, sprites at `$38000..$3bfff`, audio at `$3e000`, and CPU
scratch data at `$50000`. The supervisor stack starts at `$7f000`. See
[`program.as`](fixtures/program.as) for exact register values and the header
and data formats derived from HRM chapters 2-8.

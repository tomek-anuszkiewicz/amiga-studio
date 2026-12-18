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

In the Windows native app, if you have not opened a game library yet, open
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
python tools/verify/verify.py --_native-mixed-load-fps audit --output .agent/tmp/mixed-load-fps/audit
python tools/verify/verify.py --_native-mixed-load-fps bench --output .agent/tmp/mixed-load-fps/bench
```

Both commands build the example with the stored native profile. Use `--ntsc` for NTSC. Set the measurement interval with `--warmup N`, `--fields N`,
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
on the engine or Game. Each native sample starts a fresh Library game from
its managed copy of `mixed_load_fps.adf`. Each browser sample builds a game
package with the verified Kickstart and the same ADF in DF0. A fresh Player
profile starts the package at normal speed. Both routes open an ordinary
window without taking focus and use the normal Faster controls to reach
4×. Game continues to present at the normal rate. The benchmark samples
emulated fields before presentation.

The regression cases use a single 24-second measurement after warmup.
The browser engine checks its guest state against the native engine after the
same 120 fields. The report retains both traces when a Browser Engine run
needs a supporting native observation. Game records the boot progress and
the field counts at warmup start and both timing boundaries, together with the
ADF digest, renderer and scale. The browser report identifies the launched
game and DF0 disk, the storage route and the SHA-256 digest of each
distribution file.

The approved `MX-FPS-02` and `MX-FPS-04` references record windowed runs at 4×,
with native Library boot and browser package boot respectively. If the run's
launch conditions or other required inputs differ from the reference, `check`
reports `unverified`.
[Approved peak references](../../../benchmarks/mixed_load_fps_reference.json)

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

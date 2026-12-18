# Floppy FPS

The fourteen cases measure how fast the host can emulate a PAL Amiga.
Each platform runs the same five engine workloads and two Game workloads.

- Each case starts with a fresh copy of its disk image. The test programs
  are built to run from address `$1000` in Amiga Chip RAM.
- The engine cases run without a window or playback cap. Game starts in an
  ordinary window without taking focus, uses 4× speed and caps PAL
  playback at about 200 FPS. A Game sample at 190 FPS or higher fails because
  the cap can hide differences in emulation speed.
- The read and write workloads show a fixed 16-color title screen with a
  spaceship and stars. The display stays active during transfers. The
  verifier waits for the title screen and the first successful transfer.
  For idle cases it waits for the expected drive state. Then it warms up for
  one second and observes completed fields for 24 seconds.
- The verifier counts emulated fields and checks that the guest reports zero
  faults. In read and write cases it checks the transfer counter at the
  beginning, midpoint and end. The count must rise in both halves.
- The idle cases keep disk DMA off. The verifier checks the drive state for one
  emulated millisecond at each boundary. An empty drive must send no INDEX or
  read pulses.
- The write program waits for DF0 to signal READY and for the disk to be
  writable. It uses the INDEX pulse to start a timer and start writing inside
  sector 10. After timing, Game pauses between writes and the verifier
  checks the saved ADF. Each native Game case boots a managed DF0 copy in
  a fresh Library. The write case reopens that copy, compares the full scratch
  sector and checks all other bytes and the original ADF. Each browser Game
  case starts a separate package in a fresh profile. After timing, the
  verifier opens a new connection to IndexedDB and reads the stored disk
  record. The write case requires the full committed image. The read case
  requires the packaged image to match the original byte for byte and the
  changed disk record to be absent.
- A reference check passes if the case meets its workload checks and its
  measured FPS is within ±5% of a compatible reference. The check command
  succeeds when every selected case passes. The approved Game references
  record windowed runs booted from the native Library or a browser package.
  A launch mismatch with the approved reference yields an `unverified`
  comparison.
  [Approved peak references](../../../benchmarks/floppy_fps_reference.json)

For case selection, browser and ROM requirements, and fixture builds,
see the [common FPS guide](../README.md).

## Read the workload observations

Each result includes the peak window, its verdict and the original
observations under `raw`. The start, midpoint and end of `raw.sample`
record when the guest crossed each boundary. At each boundary,
`field` counts completed fields and `guest.transfers` counts the reads or
writes the guest has reported. Both counts include earlier activity.
The `fields` value counts the fields completed during measurement. Each
PAL field is a complete frame in these cases. Idle cases also record drive
checks in `raw.state_at_start` and `raw.state_at_end`.

Paula uses a write-enable signal to tell the drive when to write. It activates
the signal while sending data and turns it off after the last queued data.
In the engine write cases the test samples the drive connector after each
line. The write and the gap between writes each last longer than a line.
After timing, the test finishes the current write and compares the number
of gate closures (`completed_gates`) with the guest write count. Both include
writes from before timing began. The line samples leave the exact first gate
coordinates unavailable.

The test collects the latest contents of each changed track whose write has
ended at each field boundary and during the final drain. After timing, it
decodes the tracks and applies sector changes to the in-memory disk image.
`interpreted_sectors` counts those changes, so a sector can count again if
a later collection changes its bytes. In the engine write
cases, `raw.writeback.output_adf` identifies the updated image. For native
Game, `raw.external_adf` identifies the saved file. For browser Game,
`raw.reopened_adf` records the source and image digests, with the committed
revision for a write. The verifier checks the image
length, all 512 expected bytes in scratch sector 21 and the data on both
sides of that sector.

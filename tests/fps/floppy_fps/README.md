# Floppy FPS

The fourteen cases measure how fast the host can emulate a PAL Amiga.
Each platform runs the same five engine workloads and two Game workloads.

- Each case starts with a fresh copy of its disk image. The test programs
  are built to run from address `$1000` in Amiga Chip RAM.
- The engine cases run without a window or playback cap. Game uses 4× speed
  and caps PAL playback at about 200 FPS. A Game sample at 190 FPS or higher
  fails because the cap can hide differences in emulation speed.
- The read and write workloads show a fixed 16-color title screen with a
  spaceship and stars. The display stays active during transfers. The
  verifier waits for the title screen and the first successful transfer.
  For idle cases it waits for the expected drive state. Then it warms up for
  one second and measures for four seconds.
- The verifier counts emulated fields and checks that the guest reports zero
  faults. In read and write cases it checks the transfer counter at the
  beginning, midpoint and end. The count must rise in both halves.
- The idle cases keep disk DMA off. The verifier checks the drive state for one
  emulated millisecond at each boundary. An empty drive must send no INDEX or
  read pulses.
- The write program waits for DF0 to signal READY and for the disk to be
  writable. It uses the INDEX pulse to start a timer and start writing inside
  sector 10. After timing, Game pauses between writes and the verifier
  checks the saved ADF. Each desktop Game case boots a managed DF0 copy in
  a fresh Library. The write case reopens that copy, compares the full scratch
  sector, and checks all other bytes and the original ADF. Browser Game uses
  Manual setup with its own disposable input.
- A case passes if it meets its workload checks and its measured FPS is within
  ±5% of its compatible reference. The verifier reports `unverified` when no
  compatible reference is available. The command succeeds when every selected
  case passes. The current native Game references describe Manual boot and
  are incompatible with Library measurements.

For case selection, browser and ROM requirements, and fixture builds,
see the [common FPS guide](../README.md).

## Read the native report

The verifier saves the report in the `.agent/tmp/floppy-fps/` directory. If you
pass `--results-dir .agent/tmp/my-run`, the verifier creates a `floppy-fps`
subdirectory there and saves the report in `.agent/tmp/my-run/floppy-fps/`.
Running the default suite saves all seven native cases in `result.json`.
For an individual native report, `FL-FPS-05 engine --platform native` saves
`floppy-fps/FL-FPS-05.json` under the selected results directory.

This abbreviated example uses measurements from an earlier native FD-FPS-02
run and an example reference of 128 FPS. The current case is FL-FPS-05.
The keys and source fields below use the original run's identifiers.

```json
{
  "schema": 1,
  "scope": "FD-FPS-02",
  "source": {
    "revision": "a45811486bc7e930478961f35d595509ee70a93f",
    "worktree_sha256": "9a18dc6b582e82dde25a92640db5c1ba18d95ba1950d8bd8533fbe1cc532968e",
    "dirty": true
  },
  "cases": {
    "FD-FPS-02": {
      "workload": "write",
      "verdict": "passed",
      "fps": 129.33881473560612,
      "reference_fps": 128,
      "compatibility": {
        "workload": {"model": "A500", "memory_mib": 1, "standard": "PAL"},
        "sampling": {"settling_seconds": 1, "seconds": 4}
      },
      "artifact_sha256": "b1964bffc02b08eebf08d156e431f0ce2ba88e247117de85e8db627f63107ffe",
      "observations": {
        "sample": {
          "start": {"field": 186, "guest": {"transfers": 7}},
          "midpoint": {"field": 446, "guest": {"transfers": 20}},
          "end": {"field": 704, "guest": {"transfers": 33}},
          "midpoint_seconds": 2.0043541,
          "seconds": 4.0049849,
          "fields": 518
        },
        "writeback": {
          "completed_gates": 33,
          "interpreted_sectors": 1,
          "scratch_matches": true
        }
      }
    }
  },
  "passed": true
}
```

- `schema` is the report format version. `scope` identifies the requested set
  of tests. `cases` lists the results by case ID, and `passed` is true when
  every selected case passes.
- In `source`, `revision` is the Git commit checked out when the verifier ran.
  `dirty: true` means the checkout had local changes. `worktree_sha256` is the
  checksum that identifies those changes.
- Each case lists its `workload` and `verdict`. `reason` explains a failure or
  an unverified result. `fps` is the measured rate. `reference_fps` is the
  saved rate used for comparison, even if the comparison fails.
  `compatibility` records the settings used to match the measurement to its
  reference. Game records the graphics backend and scale. The runner checks
  viewport stability during measurement and omits actual display dimensions
  from the report. The example shows only some of the compatibility settings.
  `artifact_sha256` is the checksum of the executable used for the test.
- `observations.sample` contains the exact elapsed times and the readings at
  `start`, `midpoint` and `end`. At each point, `field` is the frame count.
  `guest.transfers` is the number of reads or writes reported by the Amiga
  program. The frame and disk transfer counts include work completed before
  the FPS measurement began. The `fields` value counts only the frames
  completed during the measurement. Each PAL field counts as one frame in
  these tests because the video is non-interlaced. Idle cases also record
  drive checks in `observations.state_at_start` and `observations.state_at_end`.

| When | Seconds since timing began | Emulated frames completed | Disk writes completed by the Amiga program |
| --- | ---: | ---: | ---: |
| Start of measurement | 0 | 186 | 7 |
| Halfway through | ~2 | 446 | 20 |
| End of measurement | ~4 | 704 | 33 |

The emulator completed 518 frames (704 minus 186). Dividing by the exact
elapsed time gives 129.34 FPS, rounded here for display. The program completed
26 writes (33 minus 7). The write counter rose from 7 to 20 in the first half
of the measurement. It rose from 20 to 33 in the second half.

Paula uses a write-enable signal to tell the drive when to write. It activates
the signal while sending data and turns it off after sending the last queued
data. In the engine write cases, the sampler uses those signal changes to mark the start and end of each
recording. After timing, the test waits for writing to finish and checks that
it captured as many complete recordings (`completed_gates`) as the Amiga
program reported writes. The count includes writes before timing began.

The test decodes each recording and applies the sector data changes it finds
to the in-memory disk image. `interpreted_sectors` counts those changes, so a
later write can count again if it changes the same sector's bytes. In the
example, 33 recordings produced one sector data change because the program
kept writing the same bytes. In the engine write cases,
`observations.writeback.scratch_matches` confirms that the expected bytes
reached the test sector and every other byte stayed the same. In the Game write cases,
the same check applies to the disk image file, and `scratch_matches` appears
directly in the case result.

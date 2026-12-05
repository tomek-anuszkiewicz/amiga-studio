# Floppy FPS

The seven tests measure how fast the host can emulate a PAL Amiga.

- Each test starts with a fresh copy of its disk image. All test programs are
  built to run from address `$1000` in Amiga Chip RAM.
- Tests 01–05 run without a window, as fast as the host can emulate
  the Amiga. Tests 06 and 07 use the player's highest playback speed in Game,
  which caps PAL playback at about 200 FPS. The verifier rejects measurements
  at or above 190 FPS in tests 06 and 07 because the cap can hide differences
  in emulation speed.
- Tests 01, 02, 06 and 07 show the same fixed 16-color title screen with a
  spaceship and stars. The display stays active during transfers, including
  in tests 01 and 02.
- In tests 01, 02, 06 and 07, the verifier waits to see the title screen and
  the first successful read or write. In tests 03–05, it waits for the drive
  state in the table below. The emulator then runs for one second to warm up.
  The verifier measures FPS for the next four seconds.
- The verifier counts emulated frames. Each program must report zero errors.
  In tests 01, 02, 06 and 07, the verifier reads the program's read or write
  count at the start of the measurement, after about two seconds and at the
  end. The count must rise in the first half and again in the second half.
- In tests 03–05, the programs perform no disk reads or writes, and disk DMA
  must stay off. At the start and end of the measurement, the verifier checks
  the drive state for one emulated millisecond. In test 05, the empty drive
  must send no INDEX or read pulses.
- In tests 02 and 07, the program waits for DF0 to be ready and for the disk
  to be writable. The drive sends one INDEX pulse per turn. The program uses
  the pulse to start a timer so it begins writing inside sector 10. After
  measuring FPS in test 07, Game pauses between writes.
- A test passes if it meets its checks and its measured FPS is within ±5% of
  its saved reference. If no matching reference is available for comparison,
  the verifier reports `unverified`. The command succeeds only if every selected
  test passes.

For case selection, browser and ROM requirements, and fixture builds,
see the [common FPS guide](../README.md).

## Read the native report

The verifier saves the report in the `.agent/tmp/floppy-fps/` directory. If you
pass `--results-dir .agent/tmp/my-run`, the verifier creates a `floppy-fps`
subdirectory there and saves the report in `.agent/tmp/my-run/floppy-fps/`.
Running all seven tests saves one `result.json` report with a result for each
case.

This abbreviated example uses measurements from an earlier FD-FPS-02 run
and an example reference of 128 FPS.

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
  these tests because the video is non-interlaced. Tests 03–05 also record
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
data. FD-FPS-02 uses those signal changes to mark the start and end of each
recording. After timing, the test waits for writing to finish and checks that
it captured as many complete recordings (`completed_gates`) as the Amiga
program reported writes. The count includes writes before timing began.

The test decodes each recording and applies the sector data changes it finds
to the in-memory disk image. `interpreted_sectors` counts those changes, so a
later write can count again if it changes the same sector's bytes. In the
example, 33 recordings produced one sector data change because the program
kept writing the same bytes. In FD-FPS-02,
`observations.writeback.scratch_matches` confirms that the expected bytes
reached the test sector and every other byte stayed the same. In FD-FPS-07,
the same check applies to the disk image file, and `scratch_matches` appears
directly in the case result.

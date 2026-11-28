# Vigilante native regression

The Vigilante test replays a cold boot and compares every ordered disk DMA
write, byte of physical RAM and pixel at the recorded checkpoints with the
approved native baseline. Each boot uses a fresh protected disk copy.

## Boot and checkpoints

The test uses verified Kickstart 1.3 and Vigilante Extended ADF on a PAL
OCS A500 with a 68000, 512 KiB of Chip RAM, 512 KiB of slow RAM and one
nominal-speed DD drive. RAM starts at zero. The MSM6242B clock starts at
UTC epoch second 631152000. The test sends no guest input.

| Checkpoint | Observation |
| --- | --- |
| Kickstart read completion | Surface 0, 7,357 words delivered, last address `$0059DC`, CCK 14,463,604 |
| Final game read completion | Surface 78, 6,004 words delivered, last address `$004FF6`, CCK 152,419,161 |
| Stable title | Completed field 2,153 at instruction `$007070`, CCK 152,948,988 |

The test stops eight completed fields after the final game read. The
baseline contains both complete RAM banks at all three checkpoints, the
720 × 568 RGB title frame and 373,570 ordered DMA writes. The test checks
the mounted disk and ROM copies against the verified originals. Two cold
boots after removing the diagnostic probes reproduced the entire baseline
in 19.24 and 19.25 host seconds.

## Run the regression

Supply `tests/apps/vigilante.adf` and the Kickstart ROM listed in the
manifests. The test reads and validates the approved captures under
`.agent/tmp/vigilante/reference/` before launching. Set
`AMIGA_VIGILANTE_BASELINE` if the read-only reference lives elsewhere.
The reference manifest records the title field offset, the byte count
and SHA-256 of each file, and the media and checkpoint identities.

```powershell
cargo test --release --locked -p gui --features desktop-app-tests --test test_vigilante -- --ignored --nocapture --exact vigilante
```

The test prints its elapsed time and a fresh evidence directory. The
`title.rgb` file stores RGB pixels in row order. Each eight-byte
big-endian `dma.bin` record contains a two-byte read number, a four-byte
Chip RAM address and a two-byte word.

To capture the same checkpoints for diagnosis, run the capture case. Its
output goes to a new evidence directory.

```powershell
$env:AMIGA_VIGILANTE_TITLE_FIELDS = '8'
cargo test --release --locked -p gui --features desktop-app-tests --test test_vigilante -- --ignored --nocapture --exact vigilante_capture
```

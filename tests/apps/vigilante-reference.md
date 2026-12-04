# Vigilante native regression

The Vigilante test cold-boots from a fresh protected disk copy. It compares
the SHA-256 digests of the ordered disk DMA writes and of both physical RAM banks
at the recorded checkpoints with the approved native baseline. It compares
the 720 × 568 RGB image from the emulator's title framebuffer with
`title.rgb`, pixel by pixel.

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
reference covers all 512 KiB of each RAM bank at all three checkpoints,
the 720 × 568 RGB title frame and 373,570 ordered DMA writes. The test checks
the mounted disk and ROM copies against the verified originals. Two cold
boots after removing the diagnostic probes matched the complete DMA, RAM
and title captures in 19.24 and 19.25 host seconds.

## Run the regression

Supply `tests/apps/vigilante.adf` and `tests/kickstarts/kickstart-1.3.rom`.
The [disk manifest](manifest.json) and [ROM manifest](../kickstarts/manifest.json)
give the required sizes and SHA-256 digests. The test reads the approved
`manifest.json` and `title.rgb`
under `.agent/tmp/vigilante/reference/` before launching. Set
`AMIGA_VIGILANTE_BASELINE` if the read-only reference lives elsewhere.
The manifest records the title field offset, the byte counts and SHA-256
digests for the captures, and the media and checkpoint identities. The test
checks the reference image against its manifest entry before booting. A
missing or invalid disk, ROM, reference manifest or reference image prevents
the test from completing the comparison. Recover the approved inputs before
rerunning.

```powershell
cargo test --release --locked -p gui --features desktop-app-tests --test test_vigilante -- --ignored --nocapture --exact vigilante
```

The test prints its elapsed time and the path to a new directory for the digest
report and title image.
The `digests.json` report records the byte count and SHA-256 of the DMA stream
and the six RAM captures. Its keys match the original capture names in the
reference manifest. For the `dma.bin` digest, the test hashes each eight-byte
record in order. The record contains a two-byte read number, a four-byte Chip
RAM address and a two-byte word, all in big-endian order. The `title.rgb`
file stores RGB pixels in row order. If two digests differ, the test prints
the capture name and both digests. If the captured title differs from the
reference image, it prints the location and RGB values of the first differing
pixel.

To diagnose a difference, run the capture case. It saves the digest report
and title image in a new directory.

```powershell
$env:AMIGA_VIGILANTE_TITLE_FIELDS = '8'
cargo test --release --locked -p gui --features desktop-app-tests --test test_vigilante -- --ignored --nocapture --exact vigilante_capture
```

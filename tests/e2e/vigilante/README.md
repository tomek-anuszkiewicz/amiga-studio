# Vigilante title checkpoint

`EXT-06` cold-boots Vigilante in the visible native window from a verified,
protected Extended ADF copy. It runs a PAL OCS A500 with a 68000, 512 KiB
of Chip RAM, 512 KiB of Slow RAM and one nominal-speed DD drive. RAM starts
at zero, the MSM6242B clock starts at UTC epoch second 631152000 and the
guest receives no input.

The owner pauses at color-clock cycle 152,948,988, after completed field
2,153 at instruction `$007070`. While the machine is paused, the owner reads
both complete RAM banks and the 720 × 568 title image. The test compares the
byte count and SHA-256 of `title-chip.bin`, `title-slow.bin` and `title.rgb`
with the [approved observations](vigilante_reference.json). The image file
stores three RGB bytes per pixel in row order. The test also compares the
mounted ADF and ROM copies with their original bytes. A missing observation
leaves the case unverified.

Supply `tests/apps/vigilante.adf` and `tests/kickstarts/kickstart-1.3.rom`
using the [ADF manifest](../../apps/manifest.json) and
[Kickstart manifest](../../kickstarts/manifest.json).

```powershell
python tools/verify/verify.py test e2e run case EXT-06
```

The test prints each matching digest and leaves the checkpoint metadata, RAM
banks and image in its reported `.agent/tmp/e2e/` directory.

## Earlier reference captures

The approved title checkpoint was eight completed fields after the final game
read. The previous native diagnostic also recorded 373,570 ordered DMA writes
and complete RAM at Kickstart read completion, the final game read and the
title. Kickstart completed after delivering 7,357 words from surface 0 at
color-clock cycle 14,463,604 and last address `$0059DC`. The final game read
delivered 6,004 words from surface 78 at cycle 152,419,161 and last address
`$004FF6`. Two qualifying cold boots matched those captures in 19.24 and
19.25 host seconds. The archived reference retains those observations.

To repeat the historical diagnostic with the verified media, use the
feature-gated `vigilante_capture` Rust test. The diagnostic hashes each DMA
record in order as a two-byte read number, a four-byte Chip RAM address and
a two-byte word, all big-endian. It writes the `digests.json` report and
`title.rgb` in a new directory.
Set `AMIGA_NATIVE_APP_PYTHON` if the diagnostic should use a different Python
executable from the one found on `PATH`.

```powershell
$env:AMIGA_VIGILANTE_TITLE_FIELDS = '8'
python tools/verify/verify.py test rust crate exchange suite test_vigilante_checkpoint_capture case vigilante_capture -- --release --features native-app-tests -- --ignored --nocapture --exact
```

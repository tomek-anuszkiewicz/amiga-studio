# Browser disk writes and local saves

`disk-write-back` opens Player packages built from test ROM and disk inputs
in visible Chromium. The packages enable machine state observation. Protected
and writable guest recordings go through the normal disk and IndexedDB
persistence paths. The suite holds and aborts real transactions and reopens
the corresponding profile to check complete committed ADF images. The progress
case opens **Game & saves** after restarting the browser and restores the
quick slot, autosave and ordinary saves. The suite also checks the production
demo separately.

The short Extended ADF recording checks a full raw revolution before and
after a protected disk write. Both the protected case and its writable
control check the guest's guarded DMA read-back and record its timing in
chipset color clocks. The valid-sector cases check committed images and
read-back after a profile reopen.

```powershell
python tools/verify/verify.py test e2e run case disk-write-back
```

For a visible run that keeps the captures after success, use the underlying
workflow with an explicit output directory. In that run's `progress`
directory, `game-and-saves-after-restart.png` shows the ordinary saves and
the quick and autosave slots. `game-and-saves-after-delete.png` shows
**Delete** beside the remaining ordinary save. Both slots offer **Load**,
as does the prepared start in `prepared-start-preview.png`.

Each `*.timing.json` file records the guest start and observed completion in
chipset color clocks, including the read counter for repeated sector reads.
It identifies whether the guest exceeded its clock budget or the host ran
out of time waiting for an observation. `committed-reopen.json` records the
stored revision and image digest across the reopen. `aborted-publication.json`
ties the failed transaction and its storage report to the live guest readback.

```powershell
python crates/gui/tests/browser_player_workflow.py --output .agent/tmp/browser-player-progress
```

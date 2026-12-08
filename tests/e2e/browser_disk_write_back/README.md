# Browser disk writes and local saves

`disk-write-back` opens Player packages built from test ROM and disk inputs
in visible Chromium. The packages enable machine state observation. Protected
and writable guest recordings go through the normal disk and IndexedDB
persistence paths. The suite holds and aborts real transactions and reopens
the corresponding profile to check complete committed ADF images. The progress
case opens **Game & saves** after restarting the browser and restores the
quick slot, autosave and ordinary saves. The suite also checks the production
demo separately.

```powershell
python tools/verify/verify.py test e2e run case disk-write-back
```

For a visible run that keeps the captures after success, use the underlying
workflow with an explicit output directory. In that run's `progress`
directory, `game-and-saves-after-restart.png` shows the ordinary saves and
the quick and autosave slots. `game-and-saves-after-delete.png` shows
**Delete** beside the remaining ordinary save. Both slots offer **Load**,
as does the prepared start in `prepared-start-preview.png`.

```powershell
python crates/gui/tests/browser_player_workflow.py --output .agent/tmp/browser-player-progress
```

# Workbench floppy copy

`APP-01` boots Workbench 1.3 from a verified Kickstart and ADF. The case starts
the game from an isolated Library, mounts the protected Source and Target
volumes, opens AmigaShell and attempts to copy everything. Workbench must
show a write-protection requester. The case dismisses it, observes the Shell
prompt and checks that DF2 has no pending recordings and accepted no new
recordings. It then compares both mounted files with their original bytes.

The case then makes only DF2 writable, repeats the copy and waits for the Shell
prompt on a fresh guest frame. Workbench can return to the Shell before it
writes the final file header and allocation bitmap. The case waits until the
same DF2 mount has published a valid allocation bitmap and the new
`payload.bin` header gives the fixture's file size. It checks these fields
from an acknowledged recording version with no pending writes, then reads
the mounted image once for the full comparison.
`xdftool` extracts the copied files from the mounted Target ADF and
the host compares them with the originals. The source files are `known.txt`,
a 65,537-byte `payload.bin` and `nested/note.txt`. A fresh application process
boots the same Library game, mounts the copied disk and reads the text using
AmigaShell.

Supply `tests/apps/workbench-1.3.adf` and `tests/kickstarts/kickstart-1.3.rom`.
Install the pinned `amitools` version in a local dependency directory. The
floppy driver also uses Pillow to read and save the guest frame.

```powershell
python -m pip install --target .agent/tmp/e2e/python amitools==0.9.1 Pillow
$env:PYTHONPATH = (Resolve-Path .agent/tmp/e2e/python).Path
python tools/verify/verify.py test e2e run case APP-01
```

The case saves the media reports and guest frames under `.agent/tmp/e2e/`.
`copy-events.jsonl` records the start, guest completion, disk write settlement
and image read in order for each COPY.
Use `python tests/e2e/floppy_copy_media.py verify workbench DIRECTORY` to
compare the files in a retained case directory. Add `--protected` to compare
the files as they should appear immediately after the refused copy.

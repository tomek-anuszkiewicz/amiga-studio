# X-Copy standard ADF copy

`APP-02` boots X-Copy v1.2 from a verified Kickstart and ADF. The Library game
opens a protected source in DF1 and a destination in DF2. Each of the 1,760
source sectors contains distinct data, with no AmigaDOS filesystem. The
initialized destination differs in every sector.

The case makes DF2 writable, selects DOSCOPY for both sides of cylinders
00–79 and observes Verify in the guest screen before clicking GO. Once X-Copy
displays `Operation complete !!` on a fresh guest frame, the case waits for the
DF2 mount to publish its recordings and clear its pending writes. It then
compares the complete source and destination ADFs with the original source
once while both files remain mounted. DF1 must still be protected. A mismatch
reports the first affected byte and its sector, cylinder and side.

Supply `tests/apps/x-copy-1.2-19881001.adf` and
`tests/kickstarts/kickstart-1.3.rom`. The floppy driver uses Pillow to read and
save the guest frame. The [Workbench setup](../workbench/README.md) shows how
to install it in the local test environment.

```powershell
python tools/verify/verify.py test e2e run case APP-02
```

Look in the reported `.agent/tmp/e2e/` case directory for the Verify selection
and completion frames and the media reports. `copy-events.jsonl` records the
start, guest completion, disk write settlement and image read in order. Use
`python tests/e2e/floppy_copy_media.py verify xcopy-ndos DIRECTORY` to repeat
the file comparison against the retained evidence.

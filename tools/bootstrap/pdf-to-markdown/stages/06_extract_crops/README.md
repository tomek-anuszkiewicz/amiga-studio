# Stage 06: Extract Graphic Crops

For each selected page, Stage 06 looks for page objects in Stages 05, 04 and
03, in that order. It skips the page if the latest available JSON has an
empty `segments` list. It crops each graphic from the original Stage 02 page PNG
using the rectangle stored in that object's `bbox` field. Coordinates are in
pixels from the page's top-left corner, and the crop excludes the bottom and
right bounds. The stage saves each crop as
`06_extract_crops/assets/<segment_id>.png`.

The stage makes no model calls and performs no reclassification, padding,
rotation or text conversion. It leaves the source PNGs and segment JSON files
unchanged. The stage writes only image assets and names each one after its
source segment. Book processing later copies these assets into its generated
version directories.

The shared [preparation cache](../../README.md#preparation-cache) stores each crop
under `tools/bootstrap/.cache/pdf/06_extract_crops/<SHA-256>/`. Its key includes
the source page PNG SHA-256, crop `bbox`, runtime identity including Pillow, and
the crop contract version. It excludes workspace paths and segment IDs.
When the stage finds a matching, complete cache entry, it restores the crop
using the current segment filename and prints `[cache]`. It computes a new
crop if the source image or box changed or the cache entry is incomplete or
damaged. Clearing the stage's outputs leaves this cache intact.

A restart from Stage 06 removes the recorded results for Stages 06 through 08
from `stage_status.json` before clearing their outputs. With `--page-ranges`, it
clears those pages' crops, repaired callouts and proofread files and keeps the
output files for other pages. Omit the range to remove all three stage output
directories and process all retained pages. `--to-stage` controls only which
stages run after the pipeline clears the outputs. Each stage that runs records
its latest result and page range. See [restart and status](../../README.md#restart-and-status).

After successful Stages 02, 04 and 05, use `--from-stage 06 --to-stage 06` to
rebuild the crops. Book import requires successful Stages 07 and 08 as well.
To prepare for import in one run, use `--from-stage 06 --to-stage 08`. If you
already rebuilt the crops, use `--from-stage 07 --to-stage 08` with the same page
selection to restore the callout and proofreading results cleared by the restart.

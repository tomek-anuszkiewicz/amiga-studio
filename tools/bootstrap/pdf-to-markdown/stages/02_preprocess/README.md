# Stage 02: Positioned Text and PNGs

Stage 02 reads the [PDF prepared in Stage 01](../01_text_layer/README.md) and
writes one `02_preprocess/page_XXXX.png` and `page_XXXX.json` for each selected
physical page, including blank pages. It renders at the `rendering.dpi` value in
the [pipeline configuration](../../config.yaml), which defaults to 300 DPI.
It extracts the text already in the PDF without running OCR or calling a model.

Before rendering or extracting text, Stage 02 tries to restore each selected
page's PNG and JSON from the [preparation cache](../../README.md#preparation-cache).
For each missing pair, it renders the page, extracts its text and caches both files.
An interrupted run retains the pages already in the cache.

The JSON records the source page number, page geometry, actual PNG dimensions,
extracted text blocks and how to translate between text and image coordinates.
Text boxes use PDF points relative to the displayed page. Later stages describe
object boxes in pixels in the original PNG. The page JSON marks text as
`prepared` when the stage extracts blocks from the prepared PDF and `none`
when it finds no blocks. Each block also stores
`char_bboxes` with one rectangle in displayed-page coordinates per Unicode
character in `text`. The rectangle for an extracted newline comes from the
preceding line's last character, so selecting a region preserves line breaks.
Adding character geometry leaves the extracted block IDs and text identical.

After Stage 01 succeeds, use the [pipeline command](../../README.md) with
`--from-stage 02 --to-stage 02`, the original `--pdf` and the intended
`--page-ranges`. Omit the range to select all pages.

# Stage 08: Proofreading

For each retained page, Stage 08 uses the first available JSON file from Stages
07, 05, 04 and 03, in that order. It skips the page if that file has an empty
`segments` list. Otherwise it sends Codex the page's text objects in order and
short excerpts from the edges of neighboring retained pages. The first request
omits the page image and the complete Stage 02 positioned text. If Codex leaves
any items unresolved, Stage 08 sends a second request with the current page
text, the unresolved items and the full Stage 02 page image. For each flagged
segment, Codex returns a correction or explains why it left the text as written.

Stage 08 uses the `08_proofreading` model settings in `config.yaml`, the shared
request cache and stage metrics. The text and image requests have separate
cache keys. The stage applies only validated `md_text` replacements and keeps
all other JSON fields and the object order. When replacements change the input,
the stage writes the complete page to `08_proofreading/page_*_segments.json`.
The stage emits only these changed page files, with no issue counts or review
reports.

Stage 08 needs the [Stage 02 page metadata](../02_preprocess/README.md)
(`02_preprocess/page_*.json`) for every retained page it reads. It also needs
the matching Stage 02 PNG for any page with unresolved items after the first
request. A missing required file stops the
stage. With authorization to rerun preparation, follow the
[restart rules](../../README.md#restart-and-status) to rerun Stages 02 through 08
for the affected physical pages.

Book import requires Stage 08 to succeed. It reads each retained page from the
latest available JSON in Stages 08, 07, 05, 04 and 03. An empty Stage 08 directory
is valid. Restarting with selected pages clears the Stage 08 page files for
those pages. Success records execution for the selected pages. Review the
assembled chapters in Book Review to assess changes against the printed PDF
and resolve remaining ambiguities.

For each page, the console shows the request, response call and cache-hit counts,
any image request, and `done` when the page is complete.
`--trace-codex` reports when a request waits, is sent, completes or fails. The
trace omits request content. With one configured worker, conversion runs on the
thread that invoked it so `Ctrl+C` can interrupt the wait between requests.
Abrupt termination can leave the last stage status as `running`. Check that no
pipeline or proofreading process remains before restarting.

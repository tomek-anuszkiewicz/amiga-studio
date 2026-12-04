# Stage 04: Filter Page Content

Stage 04 reads the selected Stage 03 page JSON files and removes objects whose
type is exactly `header`, `footer` or `thumb_index`. It preserves every remaining
object's fields, ID and relative order. Covers, contents, indexes and
other source roles remain for later manual editing. The stage makes no model
requests, inspects no images and infers no further roles.

Stage 04 writes a complete JSON file for each changed page in
`04_filter_page_content/`, keeping the original filename. Unchanged pages
stay in Stage 03. If the filter removes every object, it writes an empty
`segments` list for that page. Later stages read the empty list and omit that
page. The console reports how many pages and objects
remain and how many pages the filter emptied.

Run through the [pipeline](../../README.md) with `--from-stage 04 --to-stage 04`
after successful Stages 02 and 03. [Stage 05](../05_transform_page_tables/README.md)
reads this filtered dataset with Stage 03 as the source of unchanged pages.

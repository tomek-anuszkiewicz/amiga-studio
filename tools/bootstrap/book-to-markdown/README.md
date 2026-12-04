# Book-to-Markdown

Book-to-Markdown imports the results of completed PDF preparation into a
local book editor and exports Markdown chapters. In the editor, you can view
the source PDF alongside Working, the version you edit, and Accepted, the
version you compare it with. Obtain the PDF and prepare it with
[PDF-to-Markdown](../pdf-to-markdown/README.md) before import and review.

Run the commands below in PowerShell from the repository root.

## Local HTML review

### Background server on Windows

Start the background server to review an imported book without tying up your
console.

```powershell
./tools/bootstrap/book-to-markdown/review-server.ps1 start
./tools/bootstrap/book-to-markdown/review-server.ps1 status
./tools/bootstrap/book-to-markdown/review-server.ps1 restart
./tools/bootstrap/book-to-markdown/review-server.ps1 stop
```

The controller manages only Book Review and starts the `book-review` service
on demand. Compose owns the process. Port 8765 uses the shared Compose project
`amiga`. If you select a different port with `-Port <number>` or `BOOK_REVIEW_PORT`,
the controller uses a separate project for that checkout and port. The service
listens on the container interface and publishes the port only on host loopback.
Choose an imported book from the **Book** list at `http://127.0.0.1:8765/`.
Check `/api/status` to see whether each opened book is still rendering or has a
render error.

The controller uses `compose.yaml` beside this program and generates a mount
override that Git ignores. It defaults to `tools/bootstrap/books` for the library,
`tools/bootstrap/book-to-markdown/config.yaml` for model settings and
`.agent/tmp/book-review-diagnostics` in the primary checkout for container
diagnostics. The controller creates that default diagnostics directory on start.
Controller settings and logs stay in `.agent/tmp/book-review`.
Set `BOOK_REVIEW_LIBRARY`, `BOOK_REVIEW_CONFIG` or `BOOK_REVIEW_DIAGNOSTICS` to
use explicitly selected paths. For explicit diagnostics, choose an existing
directory that neither contains the library nor sits inside it. In the primary
checkout and the checkout running the controller, the diagnostics directory
cannot be `.agent/tmp` or one of its parents. It also cannot contain, equal, or
sit inside `.agent/tmp/book-review`, `.agent/tmp/workflow-TA`,
`.agent/tmp/integration` or `.agent/task-archives`. Keep the configuration and
any authentication file outside the writable library and diagnostics roots.
Existing source PDFs, identity files, preparation directories and
copied PDF pages are read-only mounts. The library catalog is read-only. The
editor needs write access to each existing imported variant directory to save
review changes. **Accept Changes** replaces Accepted with the latest rendered
Working bundle, then updates the variant's root `book.json`. If updating that
file raises an error, the editor tries to restore the previous Accepted bundle.
An abrupt process stop between the two replacements can leave Accepted and the
root recipe out of sync. **Discard Changes** replaces Working with Accepted in a
separate operation. Assets stay in the variant directories on the host. Restart
with a fresh mount override after importing another variant or changing its
source layout.

The image combines the pinned Python and JavaScript dependencies with bundled
Chromium. Host `book_review.py` continues to default to Edge.

Before switching an existing default-port installation to `amiga`, stop it
with its original controller and settings. Use the same checkout and mount
settings for subsequent lifecycle commands. Stop any old native server before
using Compose. Foreground servers, Compose servers and explicit book-writing
jobs all use the variant's `.book-review-writer` directory to claim it for
writing. The process claims the variant before opening it and releases the
claim after its writers finish. An interrupted process can leave an empty claim
directory. Confirm that every writer for that variant has exited before removing
the directory.

The list finds imported books at `tools/bootstrap/books/<book-id>/<variant>/working/book.json`.
It takes names from the book directories and includes variant names when a book
has multiple imported variants. Import a book before opening it and reload the
catalog after importing to refresh the list. Opening the catalog only lists
existing imports. Selecting a book starts rendering.

Each book has its own URL, Working/Accepted data, render queue, task state, last
PDF page and PDF pane width. Switching books reloads the editor, clearing open
dialogs and temporary selections. Reopening the catalog restores the last
selected book when it is still available. Separate browser tabs can edit
different books without changing each other's selection. The server settings
control the render viewport and browser channel. The shared `config.yaml` holds
the Codex model settings, and each book's recipe holds its table of contents
settings. Use only one server or standalone renderer for a book at a time.

Working updates refresh changed chapters while retaining unchanged elements and
their expanded details. Images and document styles are reused by content hash
across Working and Accepted. Source text is cached by recipe and source-page
version; changes to a source page invalidate the affected text.

#### Enable Codex in the container

Check the Windows sign-in with `codex login status`. Use `codex login` and
choose ChatGPT if you need to sign in. Book Review starts its own Codex process
inside the container and uses your ChatGPT sign-in.

To add or change authentication on an existing instance, first let edits
finish. Run `./tools/bootstrap/book-to-markdown/review-server.ps1 stop`
from the owning checkout with that instance's existing port and mount settings.
The controller uses those settings to identify the container. Then select the
private login file and keep the intended library and other mounts for the next start.

```powershell
$CodexHome = if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $env:USERPROFILE '.codex' }
$env:BOOK_REVIEW_AUTH = Join-Path $CodexHome 'auth.json'
./tools/bootstrap/book-to-markdown/review-server.ps1 start
```

Use the actual file-based ChatGPT login if it lives at another path. Keep
`auth.json` outside the repository, the image build context and writable
mounts. The controller passes the path to Compose as a read-only mount. At
startup the container copies the file into its temporary Codex home. Use the
same authentication path for later controller commands. If the copied login
expires, refresh the selected login on Windows and recreate the service.
Check Codex with a small edit on a disposable imported book.

#### Move Book Review to the primary checkout

For service development, use a separate port and a disposable, independent
library. For example, select that library with `BOOK_REVIEW_LIBRARY` and run
`./tools/bootstrap/book-to-markdown/review-server.ps1 start -Port 18765`
from the task checkout. Stop that instance from the task checkout when you finish.
To try the service from the worktree on the default port with the usual library,
stop the existing instance before you start the worktree instance. Each
variant allows one writer at a time.

After merging changes to the installed service, check its current checkout.
Run `docker compose ls` or inspect the container's
`com.docker.compose.project.config_files` label. The controller checks those
paths before it acts. Even a stopped container created from the worktree must
be removed before the controller in the primary checkout can manage port 8765.

Before removing the worktree, let active edits finish and identify the current
port and mount settings. Use the recorded library, configuration, diagnostics
and optional authentication paths. If any required input is inside the worktree,
make it available in the surviving checkout before removal. With the original
settings and port, run `./tools/bootstrap/book-to-markdown/review-server.ps1 stop`
from the owning checkout. It stops and removes just `book-review`.
Then select the surviving settings and
run these commands from the primary checkout for the usual service.

```powershell
./tools/bootstrap/book-to-markdown/review-server.ps1 start -Port 8765
./tools/bootstrap/book-to-markdown/review-server.ps1 status -Port 8765
```

Confirm the expected library at `http://127.0.0.1:8765/` and in `/api/status`.
If the expected library is imported, open a known book to confirm the service
can use it.

### Starting a new review

Install the local review dependencies once. Use Node.js 22.12.0 or later for
the KaTeX packages.

```powershell
python -m pip install -r tools/bootstrap/book-to-markdown/requirements.txt
npm install --prefix tools/bootstrap/book-to-markdown --ignore-scripts
```

The renderer uses installed Microsoft Edge by default. To use bundled Chromium
instead, run `python -m playwright install chromium` and pass `--channel=`
to `book_review.py`.

Prepare the selected PDF pages through [Stage 08](../pdf-to-markdown/stages/08_proofreading/README.md).
Before importing, check the `success` records for Stages 02, 06, 07 and 08 in
the variant's `pdf-to-markdown/stage_status.json`. Each record describes the
last run of that stage. Check the files for the pages you intend to review.

Import reads `page_*_segments.json` from Stages 08, 07, 05, 04 and 03, using
the first file it finds for each page in that order. Stages 04, 05, 07 and 08
write only changed pages, so their directories can be empty after successful
preparation. An empty `segments` list in the selected file excludes that page.
Import uses every retained page in physical-page order, regardless of the last
invocation's page range. It uses Stage 02 `page_*.json` for PDF text references
and copies the Stage 02 `page_*.png` files for the PDF pane. Each graphic needs
its Stage 06 crop at `06_extract_crops/assets/<segment_id>.png`.

When import parses Markdown math, it decodes named and numeric HTML entities
for angle brackets into `<` and `>` before creating PDF text references.
This decoding is confined to angle-bracket entities in parsed math. It leaves
code, preformatted text and ordinary HTML entities as written.

Use `import` for a fresh review. After checking stage status, it deletes
`working/`, `accepted/` and `pdf/pages/` before reading the page files.
This discards the edits and settings in those bundles. A missing or unreadable
input discovered after deletion can leave the review incomplete. A successful
import writes a new Working recipe and Markdown, copies the PDF page PNGs and
reports the number of imported elements. The variant-root `book.json` remains
on disk. To resume an existing review, open it in the browser.

```powershell
$Book = "tools/bootstrap/books/test-book-example-4567/78e52f075e17"
python tools/bootstrap/book-to-markdown/book_review.py import --book $Book
python tools/bootstrap/book-to-markdown/book_review.py render --book $Book
./tools/bootstrap/book-to-markdown/review-server.ps1 start
```

The first render initializes the Accepted comparison bundle from Working.
Selecting a book also renders when needed, so the separate `render` command
is optional. Choose the imported book in the browser after starting the server.
Choose **Accept Changes** when you want to save the intended recipe at the
variant root.

For a foreground server, run
`python tools/bootstrap/book-to-markdown/book_review.py serve`
and stop it with Ctrl+C. Use `--port` to change the port. Use `--width` to
change the browser viewport used during preparation. The displayed document
width is separate.

### Reconstructing a cloned book

Use the variant's matching `source.pdf` and accepted recipe at the variant root
to rebuild the local editor files. `import-book` stops if `working`, `accepted`
or `pdf/pages` already exists, even if it is empty.

```powershell
$Book = "tools/bootstrap/books/test-book-example-4567/78e52f075e17"
python tools/bootstrap/book-to-markdown/book_review.py import-book --book $Book
python tools/bootstrap/book-to-markdown/book_review.py render --book $Book
./tools/bootstrap/book-to-markdown/review-server.ps1 start
```

`import-book` runs PDF Stages 01 and 02 for the full source, generating the OCR
PDF, positioned text and page PNGs. It copies the page PNGs into the editor,
extracts image crops from `book.json` PDF regions, copies the accepted recipe to
`working/book.json`, and exports Markdown. It does not run model conversion,
proofreading or the draft-generating `import` command. The first render creates
Accepted from the restored Working recipe and leaves the root `book.json` intact.

The command checks `source.json` when present and compares a tracked
`source-ocr.json` with the OCR profile and processed page selection. OCR PDF
bytes may differ across preparation runs. If they do, `import-book` reports the
difference and checks that the saved text ranges still resolve. Reliable source
references require a matching source PDF and stable positioned text.
For each element with an asset, the recipe must use `assets/<element-id>.png`
and exactly one PDF region. `import-book` rejects other paths, including those
for rotated images, and assets that name zero or multiple regions. The current
command has no input for supplying an edited asset or an image transformation
to reconstruct these recipes. After reconstruction, run
[source validation](#source-validation) and inspect the PDF. A range can pass
validation while pointing to the wrong printed occurrence.

### Continuing a review

Edit Working in the browser. Compare it with the original prepared pages in
the PDF pane and with the Accepted baseline. After the latest Working revision
renders successfully and any Codex task finishes, **Accept Changes** copies
Working to Accepted and saves its recipe to the variant-root `book.json`.
When the current rendered Working revision differs from Accepted,
**Discard Changes** restores the complete Working bundle from Accepted. An
element's **Discard** restores that element's properties if it has an Accepted
version. These actions update local review files.

Use **Book Actions → Clean direct book text** to preview possible PDF references
for plain book text. Confirm each proposed occurrence against the PDF before
applying it. **Show source differences** helps with that review by marking
source-backed corrections in yellow, accepted text without a source address
in blue and plain text awaiting a source match or an accepted exception in
purple. Transcription quality still depends on checking the source.

Use **Book Actions → List unmatched book text** to find text without a PDF
source reference, including accepted literals, chapter titles and hidden
elements. Each listed fragment includes its PDF page, element and context.
The list includes words and numbers inside formulas and omits HTML tags and math
command names. This is a read-only action. The statistics count all fragments
and report how many contain at least three letters. Only those fragments appear
in the list. Digits and punctuation do not count toward the threshold.
Use **Go to Book** beside a fragment to navigate to its element and highlight
the text. Navigation also reveals a hidden element when necessary.

Use **Book Actions → Rename Chapters** to edit Working chapter titles and Markdown
filenames together. The generated table of contents has its own entry. Each
chapter title is separate from its filename. The editor aligns changed titles
to PDF text blocks where possible. **Clean direct book text** checks title text
that still has no reference, including an edited contents title.
Filenames must be unique `.md` names within the bundle. Saving a rename updates
the Working Markdown exports and contents links and removes the old generated
filenames. **Accept Changes** copies the renamed files to Accepted and saves
the renamed recipe at the variant root.

After the current revision renders, refresh the complete Working Markdown export.

```powershell
python tools/bootstrap/book-to-markdown/book_review.py export --book $Book
```

After accepting the final revision, run `publish` to copy its Markdown chapters
and referenced images into `Obsidian/Amiga/Reference/<book-directory>/`. The
destination must be absent, the root and Accepted recipes must match, and all
the named Markdown files and visible image assets must exist in Accepted.

```powershell
python tools/bootstrap/book-to-markdown/book_review.py publish --book $Book
```

The directory name comes from the book directory above the variant. Publication
takes the files already in Accepted, then converts generated block links to
ordinary Markdown links to chapter headings and leaves review-only element
anchors and Obsidian block IDs out of the published copy.
Repeated heading text receives a numeric suffix in the published chapter and
contents entry so every link names one heading. Publication also writes each
visible image's `description` from the accepted root `book.json` to
`assets/<image-name>.txt` when the image has a description. The command omits
hidden images. On success, the command prints the destination and the counts
of images and descriptions.
Each published contents link uses a relative chapter path and percent-encoded
heading text after `#`, such as `#Horizontal%20Beam%20Position`. A preview
jumps to the heading only if it resolves fragments in this format. The review
exports use Obsidian block links so identical headings retain distinct
destinations during editing.
Before a commit, review each published Markdown file and add the `book`,
`chapter`, and content-based tags described in
[Reference Book Metadata](reference-book-metadata.md).
The commit check reports missing structural metadata. An agent asks before
editing frontmatter. Git delivery and [RAG indexing](../../../.agents/skills/TA-RAG-index-amiga/SKILL.md)
require separate requests.

## Book authoring sequence

1. Prepare the source PDF through [Stage 08](../pdf-to-markdown/stages/08_proofreading/README.md).
2. Import once, then arrange and correct chapters and elements in Working.
3. Run [source validation](#source-validation) and inspect source differences
   against the PDF. A valid address can still point to the wrong repeated text.
4. Review page corrections, chapter organization, formatting, tables, graphics,
   and PDF source selections.
5. Review the rendered book and exports, then accept the intended revision.
   When requested, commit its `book.json` with the matching `source.json`.
   Preparing the four manual recipes remains in the
   [roadmap](../../../ROADMAP.md#step-11-four-manual-pdf-to-book-json-conversion).

With a matching PDF and a committed recipe, you can reconstruct the book,
add descriptions, publish Markdown and index it for RAG.

## Documentation bootstrap from an accepted `book.json`

Repeat this sequence for each reviewed book. The variant needs its accepted
`book.json`, matching `source.pdf`, and `source.json`. Check the full source
SHA-256 as described in the [source catalog](#source-catalog-and-variant-layout).
The RAG CLI and shared index state file are configured in the
[developer setup](../../../.agents/references/developer-setup.md#5-domain-hardware-knowledge-local-vector-rag-amiga-rag).

1. Run `book_review.py import-book --book <variant-directory>` to rebuild the
   editor from the accepted recipe and PDF. Then render and open the review
   server as in [reconstructing a cloned book](#reconstructing-a-cloned-book).
   The Working, Accepted and copied PDF page paths must all be absent. Open
   the existing book to resume an active review.
2. Validate the reconstructed book and inspect its text, tables, graphics,
   chapter links, and PDF references. If image or table descriptions are still
   missing, use the Book Review Codex actions on Working, inspect the results
   against the PDF, and choose **Accept Changes**. This updates Accepted and
   the variant-root `book.json`. Reuse descriptions already in the recipe.
   Review ASCII art in its source context.
3. Run `book_review.py publish --book <variant-directory>` after acceptance.
   It writes Markdown, images, and accepted image-description sidecars to
   `Obsidian/Amiga/Reference/<book-directory>/`. If that directory already
   exists, the command stops. Inspect the existing publication before any
   replacement.
   Review the published files and add the required [reference metadata](reference-book-metadata.md).
4. When indexing is requested after validating the published Markdown, follow the
   [RAG indexing procedure](../../../.agents/skills/TA-RAG-index-amiga/SKILL.md)
   for all three Amiga documentation scopes. The CLI skips unchanged files.

5. Check the index status and search for distinctive chapter text, table
   descriptions, and image descriptions under source `amiga`. Compare returned
   fragments with the published Markdown and image `.txt` sidecars. The
   [RAG indexing workflow](../../../.agents/skills/TA-RAG-index-amiga/SKILL.md)
   has the status and search commands.

## Source catalog and variant layout

The default local catalog stores source variants under `tools/bootstrap/books/`.

```text
tools/bootstrap/books/<book-id>/<first-12-characters-of-sha256>/
  source.pdf          # local source or assembled composite PDF
  source.json         # tracked full SHA-256
  pdf-to-markdown/    # local preparation workspace
```

The current composite Test Book variant is
`test-book-example-4567/78e52f075e17`. Its
[page tracker](../books/test-book-example-4567/78e52f075e17/test_pages_tracker.md)
records the source variants and 160-page assembly order. The other source
variants have their own `source.json` files. Git tracks the metadata, while
source PDFs and generated outputs stay local.

When acquiring a source PDF, compare its **full** SHA-256 with the variant's
`source.json`, copy the matching file to `source.pdf`, and verify the copied
file's hash. Use this command to check a downloaded file.

```powershell
Get-FileHash -LiteralPath './downloaded.pdf' -Algorithm SHA256
```

If the hash differs, obtain the matching source or create a separate variant.
Changing an existing variant's hash cannot make a different PDF equivalent.

## Editing and publication

`working/book.json` stores the authored review model. `accepted/book.json`
belongs to the local comparison bundle. **Accept Changes** also saves the
accepted recipe to the variant-root `book.json` for reconstruction and
publication. Generated Markdown, renders and assets are replaceable local
outputs. The PDF supplies
source text and graphics, and the recipe records chapter order, element roles
and visibility, Markdown structure, source regions and explicit corrections.

Source-derived `md_text`, chapter titles and filenames use Stage 02 physical
page, block and Unicode character ranges. For example,
`{{text page=3 block=1 chars=0:6}}` selects characters 0 through 5.
`{{accepted text="Vision"}}` records visible text without a PDF address.
Formatting around references remains literal Markdown or HTML.
The editor derives `resolved_md_text` for display from authored recipe content.
The [element vocabulary](elements.md) lists supported types and roles.

Import aligns the latest prepared page text with Stage 02 PDF text. OCR and
repeated phrases can make source attribution uncertain or incorrect, so the
reviewer must check the actual PDF. The recipe stores reviewed decisions so
`import-book` can use them during later reconstruction without repeating model
inference.

### Source validation

```powershell
python tools/bootstrap/book-to-markdown/book_review.py validate --book $Book
```

This read-only command checks Working recipe references and reports visible
literal content without source addresses. It prints JSON and exits with code 1
when the audit fails. A valid range still needs to be checked against the PDF
to confirm that it identifies the correct printed occurrence.

Math formatting and spacing commands need no source address. Their text
arguments still need one. Source validation reports other math commands as
`unreferenced_math_command`. The renderer checks whether it supports their
syntax.

## Codex Working task

Use **Book Actions → Codex...** for a general task across Working. When you
want descriptions, use **Book Actions → Describe images** for visible Working
graphics that lack a description. To describe one Working graphic, open its
context menu and choose **Describe image with Codex...**. For tables, use
**Book Actions → Describe tables** or the context menu's
**Describe table with Codex...**. Review the saved descriptions in Working
before accepting them. Find
the suggested tasks and description rules in [`prompts/`](prompts/). The
[element reference](elements.md#notes-legends-and-groups) defines the authored
`description` field and explains how the editor renders it.

Codex edits Working at the current revision. Accepted and PDF sources are
read-only. One-element transformations preserve source content by default and
follow the [transformation prompt](prompts/codex-edit.md). Review
changes before acceptance. **Cancel task**, Escape, and
**Stop task** interrupt the active request. Working retains edits that have
already been saved. The model and effort are selected in
[config.yaml](config.yaml).

Task and element-transform diagnostics use `book-codex-agent/<request-id>/`
and `book-codex/<request-id>/` within the selected diagnostics directory.
Foreground host runs use the current checkout's `.agent/tmp`.
The [shared conversion client guide](../conversion/README.md) explains
authentication and response caching.

## Tests

```powershell
python tools/verify/verify.py test python directory tools/bootstrap/book-to-markdown/tests
```

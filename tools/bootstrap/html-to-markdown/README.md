# HTML-to-Markdown Bootstrap Converter

This Python command-line program converts HTML documents, including Microsoft
Word exports, vintage web pages and downloaded multi-page manuals, to Markdown
for Obsidian and GitHub documentation. The generated Markdown and assets form
the initial reference knowledge base that subsequent project work uses.

`pipeline.py` processes files and calls Codex through the
[shared conversion client](../conversion/client.py). The client authenticates,
sends requests, checks that they succeeded before returning and caching responses,
and records metrics. The model follows the
[transcription prompt](references/llm-transcription-prompt.md).
Transcription results can vary between runs.

The [HTML support code](support/__init__.py) loads YAML strictly, checks
configuration and model settings, validates text requests and protects
publication.

Agent development guidance is in the [bootstrap instructions](../AGENTS.md#converter-development).

Each model request contains the transcription prompt, document title and
prepared HTML as text. For a crawl, the converter combines the page HTML into
one input with filename markers. All conversion instructions live in the
prompt file. The shared transport clears base and developer instructions and
sends no output schema or additional examples.

## Quick Start

Install the pinned SDK/runtime and dependencies, then sign in to Codex with
ChatGPT. ChatGPT sign-in is the converter's only authentication mode.

```powershell
python -m pip install -r tools/bootstrap/html-to-markdown/requirements.txt
codex login
```

Run the command from the repository root.

```powershell
python tools/bootstrap/html-to-markdown/pipeline.py `
  --input "<HTML_FILE_OR_CRAWL_DIRECTORY>" `
  --document-name "<DOCUMENT_TITLE>"
```

Give the converter a local HTML file or a directory that already contains the
crawled pages. It stages Markdown and extracted images in
`<source-directory>/workspace/html_to_markdown/`. For a single file, the source
directory is the file's parent. For a bootstrap crawl under `<book>-tmp/live/`,
the workspace belongs to `<book>-tmp/`. The current pipeline has no `--output-dir`
option and leaves `Reference` untouched during staging.

Inputs that use the same source directory share this workspace. Before converting,
the pipeline deletes its existing `.md` files and `assets/` directory. A conversion
that fails after those deletions leaves the earlier files deleted. To keep a
result, copy the Markdown and its `assets/` directory to a separate location
before running the converter again.

For both single articles and crawls, the converter expands relative links to
local `.s` assembly files into named code listings before transcription. Keep
each file beside its referring HTML file or in one of that file's subdirectories.
Conversion stops if the assembly file is missing or its path leaves that source
directory. The prompt requires the complete `m68k` listing in the referring
Markdown section, so the output needs no separate `.s` link.

Before saving, the pipeline checks for YAML frontmatter containing a mapping
and a body line that starts with `#`, a space and at least one more character.
Matching lines in fenced code blocks count. Use `replace_placeholders.py` to
resolve placeholders and `validate_links.py` to audit links as needed. For
page PNGs or standalone asset extraction, use `html_to_pages.py` or
`download_assets.py`. See the [helper commands](#7-operational-workflow).

Use `--publish` to copy the Markdown and extracted assets from the run to
the sibling of the nearest enclosing `<book>-tmp` staging directory. The
sibling has the same name without `-tmp`. For example, use
`--input "manual-tmp/live" --publish` to publish next to `manual-tmp/` in
`manual/`. The destination must be absent or an empty directory. The converter
checks this before inference and again during publication. It rejects occupied
destinations and links.

Metrics and downloaded sources remain in staging. The adjacent `config.yaml` selects
`llm.stages.html_to_markdown.model` and `reasoning_effort`, with separate timeout and
concurrency settings. Use `--config` for another explicit YAML file and `--cache-dir`
for a disposable pilot cache. The baseline is `gpt-6.1-sol` / `medium`, concurrency 1.
Invalid configuration, authentication failures and inference failures stop
conversion. The converter never falls back to PDF configuration or a DOM
result in place of Codex.

The [shared conversion client](../conversion/README.md) caches only completed,
validated responses under `tools/bootstrap/.cache/codex` and writes
`.conversion-metrics.json` beside the output. Cached usage belongs to the
original request.

Optional page rendering requires Chrome, Chromium, or Edge and PyMuPDF. Install
PyMuPDF through the [PDF-to-Markdown requirements](../pdf-to-markdown/README.md#run-an-attempt).
Image crop extraction requires Pillow.

---

## Conversion contract

The [transcription prompt](references/llm-transcription-prompt.md) is the sole
owner of content fidelity, metadata, formatting hierarchy, crawl consolidation
and table-of-contents rules. Use that prompt to review or change the inference requirements. This README
covers how to run the converter, prepare its inputs and publish its output.

## 7. Operational Workflow

Use `pipeline.py` for normal conversion. It extracts assets and transcribes the
HTML. Run the separate commands below when you need to extract assets on their
own, inspect page layout, resolve image placeholders or audit links.

### Phase 1: Download & Prepare Assets
Run `download_assets.py` to extract, copy or download all images referenced
by the HTML document or by all HTML files in a crawl directory. The script
places the images in `assets/` and generates technical `.txt` sidecars.
```powershell
# For single HTML file:
python tools/bootstrap/html-to-markdown/scripts/download_assets.py `
  --html "Obsidian/Amiga/Reference/DocFolder/doc.html" `
  --assets-dir "Obsidian/Amiga/Reference/html-sandbox/assets"

# For multi-page HTML directory crawl:
Get-ChildItem "Obsidian/Amiga/Reference/DocFolder/*.html" | ForEach-Object {
  python tools/bootstrap/html-to-markdown/scripts/download_assets.py `
    --html $_.FullName `
    --assets-dir "Obsidian/Amiga/Reference/html-sandbox/assets"
}
```
To inspect page layout, give `html_to_pages.py` an HTML file. It writes numbered
page PNGs and a `manifest.json` to the output directory. You can also supply
those PNGs to the placeholder resolver for crops.
```powershell
python tools/bootstrap/html-to-markdown/scripts/html_to_pages.py `
  --input "Obsidian/Amiga/Reference/DocFolder/doc.html" `
  --output-dir "Obsidian/Amiga/Reference/html-sandbox/pages" `
  --resolution 200
```

### Phase 2: LLM Transcription
HTML layouts can use tables, non-standard CSS and nested tags. Codex transcribes
the document text and structure from a text request containing the
[transcription prompt](references/llm-transcription-prompt.md), the prepared HTML
and the title. The prompt defines the resulting Markdown, including metadata,
code, tables, callouts, contents and image placeholders.

### Phase 3: Resolve Image Placeholders
Give `replace_placeholders.py` the Markdown file or directory and the location
of its source images. For crop placeholders, also give it the directory of
rendered page PNGs. Set `--assets-dir` to the `assets/` directory beside the
Markdown. The script copies images or writes crops there, updates the Markdown
with image links and reports the number of replacements. Check its warnings for
missing inputs.
```powershell
python tools/bootstrap/html-to-markdown/scripts/replace_placeholders.py `
  --markdown "Obsidian/Amiga/Reference/html-sandbox/doc.md" `
  --assets-dir "Obsidian/Amiga/Reference/html-sandbox/assets" `
  --source-assets-dir "Obsidian/Amiga/Reference/DocFolder" `
  --pages-dir "Obsidian/Amiga/Reference/html-sandbox/pages"
```

### Phase 4: Link Integrity & Asset Audit
Give `validate_links.py` a Markdown file or directory. It checks relative link
and image paths and heading anchors within each document. For links to another
document, it checks the file path. It skips remote URLs.
```powershell
python tools/bootstrap/html-to-markdown/scripts/validate_links.py `
  "Obsidian/Amiga/Reference/html-sandbox/doc.md"
```
The summary reports the number of links scanned and issues found. The audit
target is zero broken paths, broken anchors and warnings.

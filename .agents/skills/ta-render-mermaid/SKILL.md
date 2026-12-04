---
name: ta-render-mermaid
description: Render all Mermaid diagrams in a Markdown file, one selected block, or raw Mermaid source to local PNGs for visual inspection without using the desktop.
---

# Preview Mermaid diagrams

Use the local renderer for Markdown diagram inspection and for checking new or
edited Mermaid blocks. Run from the repository root.

```powershell
python .agents/skills/ta-render-mermaid/scripts/render_mermaid.py "Obsidian/Amiga/Design/DMA.md"
python .agents/skills/ta-render-mermaid/scripts/render_mermaid.py ".agents/skills/README.md" --diagram 2
python .agents/skills/ta-render-mermaid/scripts/render_mermaid.py ".agent/tmp/example.mmd"
```

By default, the script renders every Mermaid block and logs its opening line.
Use `--diagram N` to select the Nth Mermaid block, starting at 1. For raw
Mermaid, pass a `.mmd` or `.mermaid` file, or pipe UTF-8 source to the script
with `-` as the input path.

Open each requested PNG with the local image viewer. Check that the complete
diagram is visible and that labels and connections are readable. Use
`--width` for a wider viewport when needed. The script creates a fresh
directory under `.agent/tmp/mermaid-preview/` by default. To choose another
location, pass a new directory with `--output-dir`.

The script uses the installed VS Code Markdown preview bundle with a light
theme and a headless browser. It needs Python with `markdown-it-py` and
`playwright`. If Chrome is unavailable, select an installed browser with
`--channel msedge` or `--channel chromium`. If VS Code is outside the layout
found through `code` on PATH, pass its `resources/app` directory with
`--vscode-app`. Remote resources are blocked.

Report the source locations and paths of the inspected images. The command
returns a failure status when a selected diagram fails and keeps PNGs for
successful diagrams. Report missing prerequisites or rendering errors with
their diagnostics.

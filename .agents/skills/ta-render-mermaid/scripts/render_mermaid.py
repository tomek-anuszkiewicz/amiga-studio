"""Save local previews of Mermaid diagrams using the installed VS Code renderer."""

import argparse
from dataclasses import dataclass
from html import escape
import json
from pathlib import Path
import re
import shutil
import sys
import tempfile

try:
    from markdown_it import MarkdownIt
    from playwright.sync_api import Error as BrowserError, sync_playwright
except ImportError as error:
    raise SystemExit(f"Use a Python environment with markdown-it-py and Playwright ({error}).")


ROOT = Path(__file__).resolve().parents[4]
EXTENSION = Path("extensions/mermaid-markdown-features")
PREVIEW_SCRIPT = "markdown-preview.js"
ORIGIN = "https://mermaid-preview.invalid/"


@dataclass(frozen=True)
class Diagram:
    number: int
    line: int
    source: str


def read_diagrams(input_path):
    if input_path == "-":
        return [Diagram(1, 1, sys.stdin.buffer.read().decode("utf-8-sig"))]
    path = Path(input_path)
    source = path.read_text(encoding="utf-8-sig")
    if path.suffix.lower() in {".mermaid", ".mmd"}:
        return [Diagram(1, 1, source)]
    if path.suffix.lower() not in {".md", ".markdown"}:
        raise ValueError("Use a Markdown file, a .mmd or .mermaid file, or - for raw Mermaid.")
    blocks = [
        token for token in MarkdownIt("commonmark").parse(source)
        if token.type == "fence" and token.info.strip().lower() == "mermaid"
    ]
    return [
        Diagram(number, token.map[0] + 1, token.content)
        for number, token in enumerate(blocks, start=1)
    ]


def find_extension(app_path):
    candidates = []
    if app_path:
        candidates.append(app_path)
    else:
        command = shutil.which("code")
        if command:
            launcher = Path(command).resolve()
            installation = launcher.parent.parent
            if launcher.suffix.lower() == ".cmd":
                # The Windows launcher identifies the active VS Code build.
                active = re.search(
                    r"%~dp0\.\.\\([^\\]+)\\resources\\app\\out\\cli\.js",
                    launcher.read_text(encoding="utf-8-sig"),
                )
                if active:
                    candidates.append(installation / active[1] / "resources/app")
            candidates.extend((installation, installation / "resources/app"))
    for candidate in candidates:
        extension = candidate / EXTENSION
        if (extension / "webview-out" / PREVIEW_SCRIPT).is_file():
            return extension
    raise ValueError("Cannot find the VS Code Mermaid preview. Supply --vscode-app with its resources/app path.")


def preview_html(diagrams):
    sections = [
        f'<section data-diagram="{diagram.number}"><div class="mermaid">'
        f'{escape(diagram.source)}</div></section>'
        for diagram in diagrams if diagram.source.strip()
    ]
    return (
        '<!doctype html><meta charset="utf-8">'
        '<style>body{margin:16px;background:white} section{margin-bottom:16px}'
        '.mermaid svg{display:block}</style>'
        + "".join(sections)
        + f'<script type="module" src="{PREVIEW_SCRIPT}"></script>'
    )


def render_diagrams(diagrams, input_path, output, extension, channel, width):
    preview = preview_html(diagrams)
    modules = {path.name: path for path in (extension / "webview-out").glob("*.js")}
    version = json.loads((extension / "package.json").read_text(encoding="utf-8"))["version"]

    def serve_preview(route):
        url = route.request.url
        if url == ORIGIN:
            route.fulfill(body=preview, content_type="text/html; charset=utf-8", headers={
                "Content-Security-Policy": (
                    "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src data:"
                )
            })
        elif url.startswith(ORIGIN) and url[len(ORIGIN):] in modules:
            route.fulfill(path=modules[url[len(ORIGIN):]], content_type="application/javascript")
        else:
            route.abort()

    failures = 0
    with sync_playwright() as playwright, playwright.chromium.launch(channel=channel, headless=True) as browser:
        print(f"VS Code Mermaid extension {version}, Chromium {browser.version}, output {output}", flush=True)
        context = browser.new_context(
            viewport={"width": width, "height": 900}, color_scheme="light", service_workers="block",
        )
        context.route("**/*", serve_preview)
        page = context.new_page()
        page.goto(ORIGIN, timeout=30000)
        for diagram in diagrams:
            location = f"{input_path}:{diagram.line} (diagram {diagram.number})"
            try:
                if not diagram.source.strip():
                    raise ValueError("Empty Mermaid source.")
                section = page.locator(f'[data-diagram="{diagram.number}"]')
                result = section.locator(".mermaid > svg, .mermaid-error")
                result.wait_for(state="attached", timeout=15000)
                if result.evaluate("(element) => element.classList.contains('mermaid-error')"):
                    raise ValueError(result.inner_text(timeout=5000))
                destination = output / f"diagram-{diagram.number}.png"
                result.screenshot(path=destination, timeout=15000)
                print(f"{location} -> {destination}", flush=True)
            except (BrowserError, ValueError) as error:
                failures += 1
                print(f"{location}: {error}", file=sys.stderr, flush=True)
    return 1 if failures else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", help="Markdown or Mermaid file, or - for raw Mermaid on standard input")
    parser.add_argument("--diagram", type=int, help="Render only this Mermaid block, counting from 1")
    parser.add_argument("--output-dir", type=Path, help="New directory for the PNG files")
    parser.add_argument("--vscode-app", type=Path, help="Path to the installed VS Code resources/app directory")
    parser.add_argument("--channel", choices=("chrome", "msedge", "chromium"), default="chrome",
                        help="Playwright browser channel (default: chrome)")
    parser.add_argument("--width", type=int, default=1600, help="Viewport width in pixels (default: 1600)")
    args = parser.parse_args()
    if args.width < 320:
        parser.error("--width must be at least 320 pixels")

    try:
        diagrams = read_diagrams(args.source)
        if not diagrams:
            raise ValueError(f"{args.source}: no Mermaid blocks found.")
        if args.diagram is not None:
            if not 1 <= args.diagram <= len(diagrams):
                raise ValueError(f"Diagram must be between 1 and {len(diagrams)}.")
            diagrams = [diagrams[args.diagram - 1]]
        extension = find_extension(args.vscode_app)
        if args.output_dir is None:
            preview_root = ROOT / ".agent/tmp/mermaid-preview"
            preview_root.mkdir(parents=True, exist_ok=True)
            output = Path(tempfile.mkdtemp(prefix="run-", dir=preview_root))
        else:
            output = args.output_dir.resolve()
            output.mkdir(parents=True)
        return render_diagrams(diagrams, args.source, output, extension, args.channel, args.width)
    except (BrowserError, OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())

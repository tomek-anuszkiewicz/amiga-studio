"""Check model request and failure behavior in the HTML conversion pipeline."""

import importlib.util
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "tools/bootstrap"))
sys.path.insert(0, str(ROOT / "tools/bootstrap/conversion/tests"))
from conversion_client_fixtures import ConversionClientFixture, FakeTransport


spec = importlib.util.spec_from_file_location("html_pipeline", ROOT / "tools/bootstrap/html-to-markdown/pipeline.py")
html = importlib.util.module_from_spec(spec)
spec.loader.exec_module(html)


class HtmlPipelineTests(ConversionClientFixture):
    def test_html_request_contains_only_prompt_and_source(self):
        transport = FakeTransport()
        prompt_file = ROOT / 'tools/bootstrap/html-to-markdown/references/llm-transcription-prompt.md'
        source = '<h1>Sample</h1><p>Body</p>'
        html.convert_with_llm(source, 'Sample', prompt_file, self.client(transport))
        self.assertEqual(transport.calls[0][1], prompt_file.read_text(encoding='utf-8') +
                         '\n\nDocument Title: Sample\n\nHTML Content:\n```html\n' + source + '\n```')
        self.assertNotIn('schema', transport.calls[0][2])

    def test_markdown_validation_runs_before_cache_write(self):
        with self.assertRaises(ValueError):
            self.client(FakeTransport(text="partial prose")).generate_text("invalid", validator=html.validate_markdown)
        self.assertFalse(self.cache.directory.exists())

    def test_frontmatter_delimiters_are_complete_lines(self):
        html.validate_markdown('---\ntitle: "Signal---timing"\n---\n# Signal timing\n')
        html.validate_markdown('---\r\ntitle: Signal\r\n---\r\n# Signal\r\n')

    def test_single_and_crawl_failures_do_not_emit_dom_fallback(self):
        source = Path(self.tmp.name) / "source"
        source.mkdir()
        (source / "index.html").write_text("<h1>Sample</h1><p>Body</p>")
        output = Path(self.tmp.name) / "output"
        output.mkdir()
        client = self.client(FakeTransport(error=RuntimeError("quota")))
        with patch.object(html, "extract_assets"):
            for function, input_path in ((html.convert_single_html, source / "index.html"), (html.convert_crawl_directory, source)):
                with self.assertRaisesRegex(RuntimeError, "quota"):
                    function(input_path, output, "Sample", client)
        self.assertFalse(list(output.glob("*.md")))


if __name__ == "__main__":
    unittest.main()

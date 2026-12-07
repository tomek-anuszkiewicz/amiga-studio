"""Check that converter and bootstrap entry points honor the publication boundary."""

from pathlib import Path
import contextlib
import importlib.util
import io
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
from publication_fixtures import PublicationFixture


class PublicationCommandTests(PublicationFixture):
    def load_pipeline(self, kind):
        root = Path(__file__).resolve().parents[4]
        spec = importlib.util.spec_from_file_location(f"publish_{kind}", root / f"tools/bootstrap/{kind}-to-markdown/pipeline.py")
        pipeline = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(pipeline)
        return root, pipeline

    def test_html_pipeline_rejects_occupied_book_before_inference_or_cleanup(self):
        self.book.mkdir()
        sentinel = self.book / "original.md"
        sentinel.write_text("original", encoding="utf-8")
        for kind in ("html",):
            root, pipeline = self.load_pipeline(kind)
            argv = ["pipeline.py", "--publish", "--config", str(root / f"tools/bootstrap/{kind}-to-markdown/config.yaml")]
            source = self.root / "Book-tmp/source.html"
            source.write_text("<p>Source</p>", encoding="utf-8")
            argv += ["--input", str(source)]
            client_name = "HtmlClient"
            with patch.object(sys, "argv", argv), patch.object(pipeline, client_name) as client:
                with self.assertRaises(FileExistsError):
                    pipeline.main()
                client.assert_not_called()
        self.assertEqual(sentinel.read_text(encoding="utf-8"), "original")
        self.assertTrue((self.output / "Chapter.md").is_file())

    def test_both_public_clis_reject_output_dir(self):
        for kind in ("pdf", "html"):
            root, pipeline = self.load_pipeline(kind)
            argv = ["pipeline.py", "--config", str(root / f"tools/bootstrap/{kind}-to-markdown/config.yaml"),
                    "--output-dir", str(self.book)]
            if kind == "html":
                argv += ["--input", str(self.root)]
            with patch.object(sys, "argv", argv), contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as error:
                    pipeline.main()
                self.assertEqual(error.exception.code, 2)

    def test_html_keeps_local_output_until_publish_without_parent_mirror(self):
        root, pipeline = self.load_pipeline("html")
        crawl = self.root / "Book-tmp/live"
        crawl.mkdir()
        (crawl / "index.html").write_text("<p>Source</p>", encoding="utf-8")
        argv = ["pipeline.py", "--input", str(crawl),
                "--config", str(root / "tools/bootstrap/html-to-markdown/config.yaml")]
        with patch.object(pipeline, "HtmlClient") as client_type, patch.object(pipeline, "extract_assets"):
            client = client_type.return_value.__enter__.return_value
            client.generate_text.return_value = "---\ntitle: Book\n---\n# Book\n"
            client.call_count, client.cached_call_count, client.metrics = 1, 0, []
            with patch.object(sys, "argv", argv):
                pipeline.main()
            self.assertTrue((self.root / "Book-tmp/workspace/html_to_markdown/Book.md").is_file())
            self.assertFalse(self.book.exists())
            self.assertFalse((self.root / "Book.md").exists())
            with patch.object(sys, "argv", argv + ["--publish"]):
                pipeline.main()
        self.assertTrue((self.book / "Book.md").is_file())
        self.assertFalse((self.book / ".conversion-metrics.json").exists())

    def test_bootstrap_rejects_occupied_book_before_download(self):
        root = Path(__file__).resolve().parents[4]
        target = self.root / "Instruction Prefetch on the Motorola 68000 Processor"
        target.mkdir()
        sentinel = target / ".keep"
        sentinel.write_bytes(b"original")
        result = subprocess.run(["pwsh", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                                 str(root / "tools/bootstrap/bootstrap_documentation.ps1"),
                                 "-Destination", str(self.root), "-Prefetch", "-Markdown", "-Publish"],
                                capture_output=True, text=True, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Publication destination is not an empty directory", result.stderr)
        self.assertFalse(target.with_name(target.name + "-tmp").exists())
        self.assertEqual(sentinel.read_bytes(), b"original")


if __name__ == "__main__":
    unittest.main()

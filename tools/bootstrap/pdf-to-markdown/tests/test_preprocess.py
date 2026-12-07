"""Check PDF preprocessing cache hits and recovery from incomplete entries."""

from pathlib import Path
import importlib.util
import sys
import tempfile
import pymupdf
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/pdf-to-markdown"))
ROOT = Path(__file__).resolve().parents[4]
from pdf_cache_fixture import PdfCacheFixture


class PdfPreprocessTests(PdfCacheFixture):
    def test_preprocessing_cache_reuses_pages_and_invalidates_changed_inputs(self):
        spec = importlib.util.spec_from_file_location(
            "cached_preprocess", ROOT / "tools/bootstrap/pdf-to-markdown/stages/02_preprocess/preprocess.py")
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        with tempfile.TemporaryDirectory() as directory:
            source, workspace = Path(directory) / "prepared.pdf", Path(directory) / "workspace"
            with pymupdf.open() as document:
                for number in range(1, 4):
                    document.new_page(width=100, height=100).insert_text((10, 30), f"Page {number}")
                document.save(source)
            stage.preprocess_pdf(source, workspace, dpi=72, page_ranges="1-2")
            output = workspace / "02_preprocess"
            saved = [(output / f"page_0002.{suffix}").read_bytes() for suffix in ("json", "png")]
            original = pymupdf.Page.get_pixmap
            rendered = []

            def render(page, *args, **kwargs):
                rendered.append(page.number + 1)
                return original(page, *args, **kwargs)

            with patch.object(pymupdf.Page, "get_pixmap", new=render):
                stage.preprocess_pdf(source, workspace, dpi=72, page_ranges="2-3")
            self.assertEqual(rendered, [3])
            self.assertTrue((output / "page_0001.json").exists())
            self.assertEqual([(output / f"page_0002.{suffix}").read_bytes() for suffix in ("json", "png")], saved)
            other = Path(directory) / "other"
            with patch.object(pymupdf.Page, "get_pixmap", side_effect=AssertionError("Must use cache")), \
                    patch.object(stage, "text_blocks", side_effect=AssertionError("Must use cache")):
                stage.preprocess_pdf(source, other, dpi=72, page_ranges="2")
            self.assertEqual([(other / "02_preprocess" / f"page_0002.{suffix}").read_bytes()
                              for suffix in ("json", "png")], saved)
            rendered.clear()
            with patch.object(pymupdf.Page, "get_pixmap", new=render):
                stage.preprocess_pdf(source, workspace, dpi=144, page_ranges="2")
            self.assertEqual(rendered, [2])
            self.assertNotEqual((output / "page_0002.png").read_bytes(), saved[1])
            with pymupdf.open() as document:
                for number in range(1, 4):
                    document.new_page(width=100, height=100).insert_text((10, 30), f"Changed {number}")
                source.write_bytes(document.tobytes())
            rendered.clear()
            with patch.object(pymupdf.Page, "get_pixmap", new=render):
                stage.preprocess_pdf(source, workspace, dpi=144, page_ranges="2")
            self.assertEqual(rendered, [2])
            self.assertIn("Changed 2", (output / "page_0002.json").read_text(encoding="utf-8"))

    def test_incomplete_preprocessing_cache_does_not_skip_rendering(self):
        spec = importlib.util.spec_from_file_location(
            "interrupted_preprocess", ROOT / "tools/bootstrap/pdf-to-markdown/stages/02_preprocess/preprocess.py")
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        with tempfile.TemporaryDirectory() as directory:
            source, workspace = Path(directory) / "prepared.pdf", Path(directory) / "workspace"
            with pymupdf.open() as document:
                document.new_page(width=100, height=100).insert_text((10, 30), "Page 1")
                document.save(source)
            from common import pdf_cache
            replace = pdf_cache.os.replace

            def interrupted(source, destination):
                if Path(destination).name == "manifest.json":
                    raise OSError("Interrupted cache publication")
                return replace(source, destination)

            with patch.object(pdf_cache.os, "replace", side_effect=interrupted):
                with self.assertRaisesRegex(OSError, "Interrupted cache publication"):
                    stage.preprocess_pdf(source, workspace, dpi=72)
            with patch.object(stage, "text_blocks", wraps=stage.text_blocks) as extract:
                stage.preprocess_pdf(source, workspace, dpi=72)
            self.assertEqual(extract.call_count, 1)


if __name__ == "__main__":
    unittest.main()

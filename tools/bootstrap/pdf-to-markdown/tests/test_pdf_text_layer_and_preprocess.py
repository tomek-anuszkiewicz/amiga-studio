"""Check the shared prepared PDF and consistent inputs between page ranges."""

from pathlib import Path
import importlib.util
import json
import shutil
import subprocess
import sys
import tempfile
import pymupdf
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/pdf-to-markdown"))
ROOT = Path(__file__).resolve().parents[4]
from common.pdf_config import load_config
from pdf_cache_fixture import PdfCacheFixture


class PdfPreparationTests(PdfCacheFixture):
    def test_pipeline_directory_reuses_shared_pdf_and_restart_keeps_it(self):
        bootstrap = ROOT / "tools/bootstrap"
        fixture_bootstrap = self.root / "tools/bootstrap"
        fixture_pipeline = fixture_bootstrap / "pdf-to-markdown"
        fixture_pipeline.mkdir(parents=True)
        # Each subprocess resolves the preparation cache relative to the imported tool tree.
        for name in ("pipeline.py", "config.yaml"):
            shutil.copyfile(bootstrap / "pdf-to-markdown" / name, fixture_pipeline / name)
        for name in ("pdf-to-markdown/common", "pdf-to-markdown/stages", "conversion"):
            shutil.copytree(bootstrap / name, fixture_bootstrap / name,
                            ignore=shutil.ignore_patterns("__pycache__", ".cache", "tests"))
        cache = fixture_bootstrap / ".cache/pdf"
        self.assertFalse(cache.exists())

        book = self.root / "book"
        book.mkdir()
        source = book / "source.pdf"
        with pymupdf.open() as document:
            for number in range(1, 4):
                document.new_page(width=200, height=200).insert_text((20, 40), f"Page {number}")
            document.save(source)

        def run_pipeline(*arguments):
            completed = subprocess.run([sys.executable, str(fixture_pipeline / "pipeline.py"), *arguments],
                                       cwd=self.root, capture_output=True, text=True)
            self.assertEqual(completed.returncode, 0, completed.stdout + completed.stderr)
            return completed.stdout

        first, second = book / "pdf-to-markdown", book / "workspace/second"
        run_pipeline("--pdf", str(book), "--page-ranges", "1-2", "--from-stage", "01", "--to-stage", "02")
        self.assertEqual((first / "config.yaml").read_bytes(),
                         (bootstrap / "pdf-to-markdown/config.yaml").read_bytes())
        prepared = book / "source-ocr.pdf"
        before, mtime = prepared.read_bytes(), prepared.stat().st_mtime_ns
        entries = list((cache / "01_text_layer").glob("*/manifest.json"))
        self.assertEqual(len(entries), 1)
        self.assertEqual(entries[0].with_name("prepared.pdf").read_bytes(), before)
        manifest = json.loads(entries[0].read_text(encoding="utf-8"))
        runtime = manifest["identity"]["runtime"]
        self.assertEqual(set(runtime), {"pymupdf", "mupdf", "python"})
        provenance = json.loads(entries[0].with_name("provenance.json").read_text(encoding="utf-8"))
        self.assertEqual({key: provenance[key] for key in runtime}, runtime)
        self.assertNotIn("platform", provenance)
        self.assertNotIn("machine", provenance)
        self.assertEqual(len(list((cache / "02_preprocess").glob("*/manifest.json"))), 2)

        output = run_pipeline("--pdf", str(book), "--workspace", str(second), "--page-ranges", "2-3",
                              "--from-stage", "01", "--to-stage", "02")
        self.assertIn("[cache] Stage 01", output)
        self.assertIn("[cache] Stage 02: restored page_0002", output)
        run_pipeline("--pdf", str(source), "--workspace", str(second), "--from-stage", "02", "--to-stage", "02")
        self.assertEqual(prepared.read_bytes(), before)
        self.assertEqual(prepared.stat().st_mtime_ns, mtime)
        self.assertEqual(sorted(p.name for p in (second / "02_preprocess").glob("*.png")),
                         ["page_0001.png", "page_0002.png", "page_0003.png"])
        self.assertEqual(len(list((cache / "02_preprocess").glob("*/manifest.json"))), 3)
        for suffix in ("json", "png"):
            self.assertEqual((first / f"02_preprocess/page_0002.{suffix}").read_bytes(),
                             (second / f"02_preprocess/page_0002.{suffix}").read_bytes())

    def test_shared_full_pdf_gives_identical_page_inputs_across_fragments(self):
        def load_stage(name, relative):
            spec = importlib.util.spec_from_file_location(name, ROOT / relative)
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            return module

        stage = load_stage("prepare_fragment", "tools/bootstrap/pdf-to-markdown/stages/01_text_layer/prepare_text_layer.py")
        preprocess = load_stage("preprocess_fragment", "tools/bootstrap/pdf-to-markdown/stages/02_preprocess/preprocess.py")
        config = load_config(ROOT / "tools/bootstrap/pdf-to-markdown/config.yaml")
        with tempfile.TemporaryDirectory() as directory:
            source, workspace = Path(directory) / "source.pdf", Path(directory) / "workspace"
            with pymupdf.open() as document:
                for number in range(1, 6):
                    page = document.new_page(width=200, height=200)
                    page.insert_text((20, 40), f"Source page {number}")
                document.save(source)
            original_bytes = source.read_bytes()
            with patch.object(stage, "tesseract_ocr", side_effect=AssertionError("Native pages must not use OCR")), \
                    patch.object(pymupdf.Page, "get_pixmap", side_effect=AssertionError("Stage 01 must not render native pages for validation")):
                prepared_path = stage.prepare_text_layer(source, workspace, config, "2,5")
            prepared = prepared_path
            with pymupdf.open(prepared) as document:
                self.assertEqual(len(document), 5)
                self.assertEqual([page.get_text().strip() for page in document],
                                 [f"Source page {number}" for number in range(1, 6)])
            self.assertEqual(source.read_bytes(), original_bytes)
            preprocess.preprocess_pdf(prepared, workspace, dpi=72, page_ranges="2,5")
            page_data = json.loads((workspace / "02_preprocess/page_0005.json").read_text())
            self.assertNotIn("pdf_sha256", page_data)
            self.assertEqual(page_data["source_index"], 4)
            self.assertEqual(page_data["prepared_index"], 4)
            original_bytes, original_mtime = prepared.read_bytes(), prepared.stat().st_mtime_ns
            other = Path(directory) / "other-workspace"
            with patch.object(stage, "text_blocks", side_effect=AssertionError("Cache hit must skip page processing")), \
                    patch.object(stage, "tesseract_settings", side_effect=AssertionError("Cache hit must skip Tesseract setup")):
                reused = stage.prepare_text_layer(source, other, config, "1-2")
            self.assertEqual(prepared.read_bytes(), original_bytes)
            self.assertEqual(prepared.stat().st_mtime_ns, original_mtime)
            preprocess.preprocess_pdf(prepared, other, dpi=72, page_ranges="1-2")
            for suffix in ("json", "png"):
                self.assertEqual((workspace / f"02_preprocess/page_0002.{suffix}").read_bytes(),
                                 (other / f"02_preprocess/page_0002.{suffix}").read_bytes())


if __name__ == "__main__":
    unittest.main()

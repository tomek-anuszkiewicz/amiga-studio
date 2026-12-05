"""Offline PDF execution, restarts and preservation of stage-owned artifacts."""

from pathlib import Path
import importlib.util
import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import pymupdf
from unittest.mock import call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/pdf-to-markdown"))
from common.pdf_config import load_config
import yaml
from common.pdf_artifacts import read_json, write_json
from common.pdf_artifacts import compact_objects
from conversion import CodexClient
from conversion.cache import ResponseCache, identity
from unittest.mock import Mock

ROOT = Path(__file__).resolve().parents[4]


class PdfArtifactIdentityTests(unittest.TestCase):

    def test_compact_artifacts_preserve_source_and_meaningful_fields(self):
        obj = {"type": "graphic", "bbox": [1, 2, 3, 4], "segment_id": "g",
               "continuation": False, "heading_level": None, "md_text": "",
               "rotation": 0,
               "metadata": {"rotation": 0, "other": "retained"}}
        meaningful = {**obj, "rotation": 90.5, "md_text": "Text", "heading_level": 2,
                      "continuation": True, "metadata": {"rotation": 15}}
        value = {"segments": [obj, meaningful, {**obj, "md_text": None}],
                 "blocks": [{"type": 0, "bbox": [0, 0, 1, 1], "text": "OCR"}]}
        before = json.dumps(value, ensure_ascii=False)
        compact = compact_objects(value)
        self.assertEqual(json.dumps(value, ensure_ascii=False), before)
        self.assertEqual(compact["segments"][0], {
            "type": "graphic", "bbox": [1, 2, 3, 4], "segment_id": "g",
            "metadata": {"other": "retained"}})
        self.assertEqual(compact["segments"][2], compact["segments"][0])
        self.assertEqual(compact["blocks"], value["blocks"])
        for key in ("rotation", "md_text", "heading_level", "continuation", "metadata"):
            self.assertEqual(compact["segments"][1][key], meaningful[key])

    def test_compact_artifact_prompt_replays_preloaded_cache(self):
        stage = "03_page_conversion"
        config = {"llm": {"stages": {stage: {"model": "gpt-6.1-sol", "reasoning_effort": "medium"}}}}
        # An identical current-format request must reuse its cached response.
        seeded_prompt = 'Frozen page:\n{"segments": [{"type": "graphic", "bbox": [1, 2, 3, 4]}]}'
        result = {"status": "completed", "text": '{"rotation": 0}', "usage": {"inputTokens": 12}}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cache = ResponseCache(root / "cache")
            metrics = root / "metrics.json"
            self.enterContext(patch.dict(os.environ, {"LLM_STAGE_METRICS_FILE": str(metrics)}))
            transport = Mock()
            transport.run.side_effect = AssertionError("Preloaded cache must avoid inference")
            with CodexClient(config, stage=stage, cache=cache, transport=transport, operation="pdf_page_to_objects") as client:
                cache.save(identity(client.selected, seeded_prompt, [], operation="pdf_page_to_objects"), result)
                path = root / "page.json"
                write_json(path, {"segments": [{"type": "graphic", "bbox": [1, 2, 3, 4],
                                              "rotation": 0, "md_text": None,
                                              "continuation": False, "heading_level": None}]})
                prompt = "Frozen page:\n" + json.dumps(read_json(path), ensure_ascii=False)
                self.assertEqual(prompt, seeded_prompt)
                self.assertEqual(client.generate_json(prompt), {"rotation": 0})
                transport.run.assert_not_called()
                self.assertEqual((client.call_count, client.cached_call_count), (0, 1))
            written = read_json(metrics)
            self.assertEqual(written["llm_cached_calls"], 1)
            self.assertEqual([request["stage"] for request in written["requests"]], [stage])

    def test_read_preserves_extracted_text_prompt_data(self):
        value = {"blocks": [{"type": 0, "bbox": [1, 2, 3, 4], "text": "Source"}]}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "page.json"
            path.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8")
            self.assertEqual(json.dumps(read_json(path), ensure_ascii=False),
                             json.dumps(value, ensure_ascii=False))

    def test_write_omits_explicit_object_defaults(self):
        value = {"segments": [{"type": "graphic", "bbox": [1, 2, 3, 4],
                              "continuation": False, "heading_level": None,
                              "md_text": "", "rotation": 0}]}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "page.json"
            write_json(path, value)
            self.assertEqual(path.read_text(encoding="utf-8"),
                             json.dumps({"segments": [{"type": "graphic", "bbox": [1, 2, 3, 4]}]},
                                        indent=2, ensure_ascii=False))


class PdfOcrValidationTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.cache = self.root / "cache"
        self.enterContext(patch("common.pdf_cache.DEFAULT_CACHE", self.cache))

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

    def test_crop_cache_restores_outputs_and_rejects_changed_or_damaged_entries(self):
        spec = importlib.util.spec_from_file_location(
            "cached_crops", ROOT / "tools/bootstrap/pdf-to-markdown/stages/06_extract_crops/extract_crops.py")
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            source = workspace / "02_preprocess/page_0001.png"
            source.parent.mkdir()
            write_json(source.with_suffix(".json"), {"page": 1, "page_id": "page_0001"})
            with stage.Image.new("RGB", (10, 10), "white") as image:
                image.save(source)
            page_file = workspace / "03_page_conversion/page_0001_segments.json"
            page_file.parent.mkdir()
            graphic = {"segment_id": "page_0001_seg_001", "type": "graphic", "role": None,
                       "bbox": [0, 0, 5, 5]}
            page = {"page": 1, "segments": [graphic]}
            write_json(page_file, page)
            stage.extract_crops(workspace, pages=[1])
            asset = workspace / "06_extract_crops/assets/page_0001_seg_001.png"
            saved = asset.read_bytes()
            asset.unlink()
            with patch.object(stage.Image.Image, "crop", side_effect=AssertionError("Must use cache")):
                stage.extract_crops(workspace, pages=[1])
            self.assertEqual(asset.read_bytes(), saved)

            original = stage.Image.Image.crop
            extracted = []

            def crop(image, box, *args, **kwargs):
                extracted.append(box)
                return original(image, box, *args, **kwargs)

            with patch.object(stage.Image.Image, "crop", new=crop):
                graphic["bbox"] = [1, 1, 6, 6]
                write_json(page_file, page)
                stage.extract_crops(workspace, pages=[1])
                self.assertEqual(len(extracted), 1)
                with stage.Image.new("RGB", (10, 10), "black") as image:
                    image.save(source)
                stage.extract_crops(workspace, pages=[1])
                self.assertEqual(len(extracted), 2)
                for cached in (self.cache / "06_extract_crops").glob("*/crop.png"):
                    cached.write_bytes(b"damaged cache entry")
                stage.extract_crops(workspace, pages=[1])
                self.assertEqual(len(extracted), 3)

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

    def test_full_document_ocr_includes_textless_pages_outside_fragment(self):
        spec = importlib.util.spec_from_file_location(
            "prepare_ocr_fragment", ROOT / "tools/bootstrap/pdf-to-markdown/stages/01_text_layer/prepare_text_layer.py")
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        config = load_config(ROOT / "tools/bootstrap/pdf-to-markdown/config.yaml")
        with tempfile.TemporaryDirectory() as directory, pymupdf.open() as ocr:
            source, workspace = Path(directory) / "source.pdf", Path(directory) / "workspace"
            ocr.new_page(width=200, height=200).insert_text((20, 40), "Recovered text", render_mode=3)
            payload = ocr.tobytes()
            with pymupdf.open() as document:
                document.new_page(width=200, height=200)
                document.new_page(width=200, height=200).insert_text((20, 40), "Native text")
                document.new_page(width=200, height=200)
                document.save(source)
            with patch.object(stage, "tesseract_settings", return_value=("eng", "unused")), \
                    patch.object(stage, "tesseract_ocr", return_value=payload) as recognize:
                prepared_path = stage.prepare_text_layer(source, workspace, config, "2-3")
            self.assertEqual(recognize.call_count, 2)
            self.assertFalse((workspace / "01_text_layer/recovery").exists())
            with pymupdf.open(prepared_path) as prepared:
                self.assertEqual(len(prepared), 3)
                self.assertEqual([page.get_text().strip() for page in prepared],
                                 ["Recovered text", "Native text", "Recovered text"])
            self.assertEqual(prepared_path.resolve(), source.with_stem("source-ocr"))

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

    def test_raw_ocr_pdf_overlay_preserves_fractional_text_and_spacing(self):
        spec = importlib.util.spec_from_file_location(
            "prepare_text_layer", ROOT / "tools/bootstrap/pdf-to-markdown/stages/01_text_layer/prepare_text_layer.py")
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        with pymupdf.open() as ocr, pymupdf.open() as target:
            raw = ocr.new_page(width=200, height=200)
            raw.insert_text((35.251, 80.503), "7 6 5 4", fontsize=12.345, render_mode=3)
            expected = raw.get_text("rawdict")
            page = target.new_page(width=200, height=200)
            stage.insert_ocr_pdf(page, ocr)
            self.assertEqual(page.get_text("text"), raw.get_text("text"))
            actual = page.get_text("rawdict")
            self.assertEqual(actual["blocks"], expected["blocks"])

    def test_failed_ocr_pdf_publishes_no_output(self):
        spec = importlib.util.spec_from_file_location(
            "prepare_text_layer", ROOT / "tools/bootstrap/pdf-to-markdown/stages/01_text_layer/prepare_text_layer.py")
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        config = load_config(ROOT / "tools/bootstrap/pdf-to-markdown/config.yaml")
        with tempfile.TemporaryDirectory() as directory:
            source, workspace = Path(directory) / "source.pdf", Path(directory) / "workspace"
            with pymupdf.open() as document:
                document.new_page()
                document.save(source)
            with patch.object(stage, "tesseract_settings", return_value=("eng", "unused")), \
                    patch.object(stage, "tesseract_ocr", return_value=b"invalid PDF"):
                with self.assertRaises(pymupdf.FileDataError):
                    stage.prepare_text_layer(source, workspace, config)
            self.assertFalse(source.with_stem("source-ocr").exists())


class PdfRestartTests(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location("pdf_pipeline", ROOT / "tools/bootstrap/pdf-to-markdown/pipeline.py")
        self.pipeline = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.pipeline)
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.workspace = Path(self.tmp.name) / "workspace"
        self.workspace.mkdir()
        self.output = self.workspace / "05_transform_page_tables"
        self.config = load_config(ROOT / "tools/bootstrap/pdf-to-markdown/config.yaml")
        self.pdf = Path(self.tmp.name) / "sample.pdf"
        self.pdf.write_bytes(b"Worker fixture")
        self.config["input"] = {"source_pdf": "../sample.pdf", "pages": list(range(5, 11))}
        (self.workspace / "config.yaml").write_text(yaml.safe_dump(self.config))
        for stage in self.pipeline.STAGE_REGISTRY:
            self.write_artifacts(stage)

    def write_artifacts(self, stage):
        directory = self.workspace / stage["dir"]
        directory.mkdir(parents=True, exist_ok=True)
        (directory / "artifact.json").write_text('{"generated":true}')
        self.pipeline.update_status(self.workspace / "stage_status.json", stage["id"], "success")

    def stage_idx(self, stage_id):
        return next(index for index, stage in enumerate(self.pipeline.STAGE_REGISTRY) if stage["id"] == stage_id)

    def run_pipeline(self, flags, worker, *, page_ranges=None):
        argv = ["pipeline.py", "--pdf", str(self.pdf), "--workspace", str(self.workspace)]
        if page_ranges:
            argv.extend(["--page-ranges", page_ranges])
        argv.extend(flags)
        with patch.object(sys, "argv", argv), patch.object(self.pipeline, "run_stage", side_effect=worker):
            self.pipeline.main()

    def test_windows_sleep_request_covers_stages_and_is_released_on_exit(self):
        for outcome in (None, RuntimeError("Worker failed"), KeyboardInterrupt()):
            with self.subTest(outcome=type(outcome).__name__), \
                    patch.object(self.pipeline.sys, "platform", "win32"), \
                    patch.object(self.pipeline.ctypes, "WinDLL", create=True) as library:
                set_state = library.return_value.SetThreadExecutionState
                set_state.return_value = 0x80000000

                def worker(*args):
                    set_state.assert_called_once_with(0x80000001)
                    if outcome is not None:
                        raise outcome
                    return True

                if outcome is None:
                    self.run_pipeline([], worker)
                else:
                    with self.assertRaises(type(outcome)):
                        self.run_pipeline([], worker)
                self.assertEqual(set_state.call_args_list,
                                 [call(0x80000001), call(0x80000000)])

    def test_filter_stage_restarts_by_registry_order(self):
        self.assertEqual(self.pipeline.resolve_stage_idx("03"), self.stage_idx("03"))
        self.assertEqual(self.pipeline.resolve_stage_idx("4"), self.stage_idx("04"))
        self.assertIsNone(self.pipeline.resolve_stage_idx("00"))
        self.assertIsNone(self.pipeline.resolve_stage_idx("02.80"))
        self.assertIsNone(self.pipeline.resolve_stage_idx("02k"))
        self.assertIsNone(self.pipeline.resolve_stage_idx("02.90"))
        self.assertIsNone(self.pipeline.resolve_stage_idx("2.9"))
        self.assertEqual(self.pipeline.STAGE_REGISTRY[-1]["id"], "08")
        self.assertEqual(self.pipeline.STAGE_REGISTRY[-1]["inputs"], ["07"])
        self.assertEqual(self.pipeline.resolve_stage_idx("04"), self.stage_idx("04"))
        before = read_json(self.workspace / "stage_status.json")["03"]
        def worker(stage, *args):
            self.assertEqual(stage["id"], "04")
            retained = read_json(self.workspace / "stage_status.json")
            self.assertEqual(set(retained), {"01", "02", "03"})
            for later in self.pipeline.STAGE_REGISTRY[self.stage_idx("04"):]:
                self.assertFalse((self.workspace / later["dir"]).exists())
            self.write_artifacts(stage)
            return True
        self.run_pipeline(["--from-stage", "04", "--to-stage", "04"], worker)
        after = read_json(self.workspace / "stage_status.json")
        self.assertEqual(after["03"], before)
        self.assertEqual(after["04"]["status"], "success")
        self.assertNotIn("05", after)
        self.assertNotIn("06", after)

    def test_range_restart_preserves_other_pages_and_removes_selected_dependents(self):
        files = []
        for stage in self.pipeline.STAGE_REGISTRY[1:]:
            directory = self.workspace / stage["dir"]
            for page in (50, 51, 58, 59):
                names = ([f"page_{page:04d}.json", f"page_{page:04d}.png"]
                         if stage["id"] == "02" else
                         [f"page_{page:04d}_segments.json"])
                if stage["id"] == "06":
                    names = [f"assets/page_{page:04d}_seg_001.png",
                             f"assets/page_{page:04d}_seg_002.png"]
                for name in names:
                    path = directory / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(b"Original page output")
                    files.append((page, path))
        predecessor = self.workspace / "01_text_layer/artifact.json"
        before = predecessor.read_bytes()

        def worker(stage, *args):
            self.assertEqual(stage["id"], "02")
            self.assertEqual(args[-1], "51,52,53,54,55,56,57,58")
            for page, path in files:
                if 51 <= page <= 58:
                    self.assertFalse(path.exists(), str(path))
                else:
                    self.assertEqual(path.read_bytes(), b"Original page output")
            self.assertEqual(predecessor.read_bytes(), before)
            self.write_artifacts(stage)
            return True

        self.run_pipeline(["--from-stage", "02", "--to-stage", "02"],
                          worker, page_ranges="51-58")

    def test_stage01_cleanup_is_document_wide_even_with_page_range(self):
        def worker(stage, *args):
            self.assertEqual(stage["id"], "01")
            self.assertFalse((self.workspace / "01_text_layer").exists())
            self.assertTrue((self.workspace / "02_preprocess/artifact.json").exists())
            self.write_artifacts(stage)
            return True

        self.run_pipeline(["--from-stage", "01", "--to-stage", "01"],
                          worker, page_ranges="51-58")

    def test_partial_page_conversion_does_not_create_final_output(self):
        (self.output / "artifact.json").unlink()
        self.output.rmdir()
        state_path = self.workspace / "stage_status.json"
        state = json.loads(state_path.read_text())
        del state["05"]
        state_path.write_text(json.dumps(state))
        executed = []

        def worker(stage, *args):
            self.assertFalse(self.output.exists(), "Table output must wait for Stage 05 execution")
            executed.append(stage["id"])
            self.write_artifacts(stage)
            return True

        self.run_pipeline(["--from-stage", "03", "--to-stage", "04"], worker)
        self.assertEqual(executed, ["03", "04"])
        self.assertFalse(self.output.exists())

    def test_missing_input_of_later_selected_branch_rejects_before_cleanup(self):
        state_path = self.workspace / "stage_status.json"
        state = json.loads(state_path.read_text())
        del state["03"]
        for stage in self.pipeline.STAGE_REGISTRY[self.stage_idx("04"):]:
            state.pop(stage["id"], None)
        state_path.write_text(json.dumps(state))
        before = (self.workspace / "04_filter_page_content/artifact.json").read_bytes()
        with self.assertRaisesRegex(ValueError, "Stage 04"):
            self.run_pipeline(["--from-stage", "04", "--to-stage", "04"],
                              lambda *args: self.fail("Worker must not run before all external inputs validate"))
        self.assertEqual((self.workspace / "04_filter_page_content/artifact.json").read_bytes(), before)

    def test_restart_tables_clears_dependents_and_preserves_prior_outputs(self):
        before = (self.workspace / "04_filter_page_content/artifact.json").read_bytes()
        other_output = Path(self.tmp.name) / "other-workspace/05_transform_page_tables/accepted.md"
        other_output.parent.mkdir(parents=True)
        other_output.write_text("Independent conversion")
        def worker(stage, *args):
            self.assertEqual(stage["id"], "05")
            for dependent in self.pipeline.STAGE_REGISTRY[self.stage_idx("05"):]:
                self.assertFalse((self.workspace / dependent["dir"]).exists())
            self.write_artifacts(stage)
            return True
        self.run_pipeline(["--from-stage", "05", "--to-stage", "05"], worker)
        self.assertEqual((self.workspace / "04_filter_page_content/artifact.json").read_bytes(), before)
        self.assertEqual(other_output.read_text(), "Independent conversion")
        state = read_json(self.workspace / "stage_status.json")
        self.assertEqual(list(state), ["01", "02", "03", "04", "05"])


    def test_explicit_restart_rebuilds_missing_output_and_later_stages(self):
        (self.workspace / "05_transform_page_tables/artifact.json").unlink()
        executed = []
        def worker(stage, *args):
            executed.append(stage["id"])
            self.write_artifacts(stage)
            return True
        self.run_pipeline(["--from-stage", "05"], worker)
        self.assertEqual(executed, [stage["id"] for stage in self.pipeline.STAGE_REGISTRY[self.stage_idx("05"):]])

    def test_explicit_page_range_is_run_scoped(self):
        original_config = (self.workspace / "config.yaml").read_bytes()
        def worker(stage, *args):
            self.assertEqual(args[-1], "6,7,8,9,10")
            self.write_artifacts(stage)
            return True
        self.run_pipeline(["--from-stage", "05", "--to-stage", "05", "--page-ranges", "6-10"],
                          worker)
        self.assertEqual((self.workspace / "config.yaml").read_bytes(), original_config)

    def test_interrupted_cleanup_has_already_invalidated_completion(self):
        with patch.object(self.pipeline, "clean_downstream_stages", side_effect=OSError("Interrupted cleanup")):
            with self.assertRaisesRegex(OSError, "Interrupted cleanup"):
                self.run_pipeline(["--from-stage", "05", "--to-stage", "05"],
                                  lambda *args: self.fail("Worker must not run"))
        state = read_json(self.workspace / "stage_status.json")
        self.assertNotIn("05", state)
        self.assertIn("04", state)

    def test_reset_tables_does_not_delete_preserved_assets(self):
        asset = self.workspace / "04_filter_page_content/assets/source.png.txt"
        asset.parent.mkdir()
        asset.write_text("Preserved source evidence")
        self.pipeline.clean_downstream_stages(self.workspace, self.stage_idx("05"), self.workspace / "stage_status.json")
        self.assertTrue(asset.exists())


    def test_missing_retained_artifact_does_not_block_restart(self):
        (self.workspace / "04_filter_page_content/artifact.json").unlink()
        executed = []
        def worker(stage, *args):
            executed.append(stage["id"])
            self.write_artifacts(stage)
            return True
        self.run_pipeline(["--from-stage", "05", "--to-stage", "05"], worker)
        self.assertEqual(executed, ["05"])

    def test_omitted_page_range_ignores_previous_config_selection(self):
        original_config = (self.workspace / "config.yaml").read_bytes()
        (self.workspace / "02_preprocess/artifact.json").unlink()
        pdf = Path(self.tmp.name) / "sample.pdf"
        executed = []
        def worker(stage, *args):
            executed.append(stage["id"])
            if stage["id"] == "02":
                self.assertIsNone(args[-1])
            self.write_artifacts(stage)
            return True
        self.run_pipeline(["--from-stage", "02", "--pdf", str(pdf)], worker, page_ranges=None)
        self.assertEqual(executed[0], "02")
        state = read_json(self.workspace / "stage_status.json")
        self.assertEqual((self.workspace / "config.yaml").read_bytes(), original_config)

    def test_resume_option_is_rejected_without_cleanup(self):
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
            self.run_pipeline(["--resume"], lambda *args: self.fail("Worker must not run"))
        self.assertEqual(error.exception.code, 2)
        self.assertTrue((self.output / "artifact.json").exists())

    def test_individual_stage_uses_matching_interval(self):
        self.run_pipeline(["--from-stage", "04", "--to-stage", "04"],
                          lambda stage, *args: self.write_artifacts(stage) or True)
        self.assertEqual(set(read_json(self.workspace / "stage_status.json")), {"01", "02", "03", "04"})
        self.assertFalse(self.output.exists())


class PdfConfigurationTests(unittest.TestCase):


    def test_all_inference_stage_pairs_are_explicit(self):
        config = load_config(ROOT / "tools/bootstrap/pdf-to-markdown/config.yaml")
        self.assertEqual(set(config["llm"]["stages"]), {"03_page_conversion", "05_transform_page_tables",
                                                        "08_proofreading"})


    def test_missing_predecessor_does_not_clear_downstream(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            workspace = root / "workspace"
            output = workspace / "05_transform_page_tables"
            output.mkdir(parents=True)
            sentinel = output / "accepted.md"
            sentinel.write_text("Accepted output")
            result = subprocess.run([sys.executable, str(ROOT / "tools/bootstrap/pdf-to-markdown/pipeline.py"),
                                     "--workspace", str(workspace), "--pdf", str(root / "source.pdf"), "--from-stage", "05", "--to-stage", "05"], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertTrue(sentinel.is_file())


class StageCompletionTests(unittest.TestCase):
    def load(self, name, relative):
        spec = importlib.util.spec_from_file_location(name, ROOT / "tools/bootstrap/pdf-to-markdown" / relative)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def test_page_worker_receives_only_current_cli_range(self):
        pipeline = self.load("selection_pipeline", "pipeline.py")
        stage = next(item for item in pipeline.STAGE_REGISTRY if item["id"] == "05")
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            args = (stage, ROOT / "tools/bootstrap/pdf-to-markdown", workspace,
                    None, workspace / "config.yaml")
            with patch.object(pipeline.subprocess, "run") as run:
                self.assertTrue(pipeline.run_stage(*args, page_ranges="64"))
                command = run.call_args.args[0]
                self.assertEqual(command[command.index("--page-ranges") + 1], "64")
                self.assertEqual(read_json(workspace / "stage_status.json")["05"]["page_ranges"], "64")
                self.assertTrue(pipeline.run_stage(*args))
                self.assertNotIn("--page-ranges", run.call_args.args[0])
                self.assertIsNone(read_json(workspace / "stage_status.json")["05"]["page_ranges"])

    def test_worker_failures_record_failed_execution(self):
        pipeline = self.load("execution_pipeline", "pipeline.py")
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            stage = next(item for item in pipeline.STAGE_REGISTRY if item["id"] == "05")
            (workspace / "04_filter_page_content/assets").mkdir(parents=True)
            args = (stage, ROOT / "tools/bootstrap/pdf-to-markdown", workspace, None, workspace / "config.yaml")
            with patch.object(pipeline.subprocess, "run", side_effect=subprocess.CalledProcessError(1, "worker")):
                self.assertFalse(pipeline.run_stage(*args))
            self.assertEqual(read_json(workspace / "stage_status.json")["05"]["status"], "failed")
            with patch.object(pipeline.subprocess, "run", side_effect=OSError("worker launch failed")):
                self.assertFalse(pipeline.run_stage(*args))
            status = read_json(workspace / "stage_status.json")["05"]
            self.assertEqual(status["status"], "failed")
            self.assertIn("worker launch failed", status["details"])


if __name__ == "__main__":
    unittest.main()

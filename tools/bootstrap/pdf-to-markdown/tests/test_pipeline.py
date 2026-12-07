"""Check PDF pipeline restart, range selection and stage completion."""

from pathlib import Path
import importlib.util
import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import call, patch
import yaml

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/pdf-to-markdown"))
ROOT = Path(__file__).resolve().parents[4]
from common.pdf_config import load_config
from common.pdf_artifacts import read_json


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


class MissingPredecessorTests(unittest.TestCase):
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

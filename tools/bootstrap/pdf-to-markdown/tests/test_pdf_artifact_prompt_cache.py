"""Check reuse of a response cached from a compact PDF artifact prompt."""

from pathlib import Path
import json
import os
import sys
import tempfile
import unittest
from unittest.mock import patch
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/pdf-to-markdown"))
ROOT = Path(__file__).resolve().parents[4]
from common.pdf_artifacts import read_json, write_json
from conversion import CodexClient
from conversion.cache import ResponseCache, identity


class ArtifactPromptCacheTests(unittest.TestCase):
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


if __name__ == "__main__":
    unittest.main()

"""Check that concurrent conversion requests preserve each recorded metric."""

import json
import os
from pathlib import Path
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "tools/bootstrap"))
from conversion.metrics import record


class ConversionMetricsTests(unittest.TestCase):
    def test_concurrent_metrics_preserve_all_calls(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "metrics.json"
            with patch.dict(os.environ, {"LLM_STAGE_METRICS_FILE": str(path)}):
                with ThreadPoolExecutor(max_workers=8) as workers:
                    list(workers.map(lambda index: record({"cached": index % 2 == 0,
                                                         "duration_seconds": 1}), range(80)))
            metrics = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(len(metrics["requests"]), 80)
            self.assertEqual(metrics["llm_calls"], 40)
            self.assertEqual(metrics["llm_cached_calls"], 40)
            self.assertEqual(metrics["llm_time_seconds"], 40)


if __name__ == "__main__":
    unittest.main()

"""Check HTML conversion configuration parsing."""

from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "tools/bootstrap"))
sys.path.insert(0, str(ROOT / "tools/bootstrap/html-to-markdown"))
from support.config import load_config, validate_config, HTML_STAGES
from conversion_client_fixtures import config


class ConfigTests(unittest.TestCase):
    def test_duplicate_missing_and_malformed_yaml(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "config.yaml"
            for content in ("llm: {}\nllm: {}", "llm: {}", "llm: [", "[]",
                            "llm:\n  stages:\n    html_to_markdown: {}\n    html_to_markdown: {}"):
                with self.subTest(content=content):
                    path.write_text(content)
                    with self.assertRaises(Exception):
                        load_config(path)

    def test_invalid_timeout_and_concurrency(self):
        for field, value in (("timeout_seconds", -1), ("timeout_seconds", float("nan")), ("timeout_seconds", True), ("concurrency", 8)):
            value_config = config()
            value_config["llm"][field] = value
            with self.assertRaises(ValueError):
                validate_config(value_config, HTML_STAGES, HTML_STAGES)


if __name__ == "__main__":
    unittest.main()

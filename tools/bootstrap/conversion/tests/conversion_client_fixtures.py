"""Provide an offline model client and per-test conversion cache."""

import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "tools/bootstrap"))
sys.path.insert(0, str(ROOT / "tools/bootstrap/html-to-markdown"))
from support.client import HtmlClient
from conversion.cache import ResponseCache


def config():
    return {"llm": {"stages": {"html_to_markdown": {"model": "gpt-6.1-sol", "reasoning_effort": "medium"}}}}


class FakeTransport:
    def __init__(self, text="---\ntitle: Sample\n---\n# Sample\n", status="completed", error=None):
        self.text, self.status, self.error = text, status, error
        self.calls = []

    def validate(self, selected, *, images=False):
        self.selected = selected

    def run(self, selected, prompt, **options):
        self.calls.append((selected, prompt, options))
        if self.error:
            raise self.error
        return {"text": self.text, "status": self.status, "usage": {"inputTokens": 12}}

    def close(self):
        pass


class ConversionClientFixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.cache = ResponseCache(Path(self.tmp.name) / "codex")
        self.metrics = Path(self.tmp.name) / "metrics.json"
        self.enterContext(patch.dict(os.environ, {"LLM_STAGE_METRICS_FILE": str(self.metrics)}))

    def client(self, transport):
        return HtmlClient(config(), transport=transport, cache=self.cache)

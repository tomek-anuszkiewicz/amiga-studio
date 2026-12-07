"""Provide a temporary PDF artifact cache for each stage test."""

from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/pdf-to-markdown"))
ROOT = Path(__file__).resolve().parents[4]


class PdfCacheFixture(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.cache = self.root / "cache"
        self.enterContext(patch("common.pdf_cache.DEFAULT_CACHE", self.cache))

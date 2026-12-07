"""Prepare a synthetic book and local workspace for publication tests."""

from pathlib import Path
import tempfile
import unittest


class PublicationFixture(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.output = self.root / "Book-tmp/workspace/html_to_markdown"
        self.output.mkdir(parents=True)
        (self.output / "Chapter.md").write_text("# Chapter\n", encoding="utf-8")
        (self.output / "assets").mkdir()
        (self.output / "assets/figure.svg").write_text("<svg/>", encoding="utf-8")
        (self.output / ".metrics.json").write_text("{}", encoding="utf-8")
        self.book = self.root / "Book"

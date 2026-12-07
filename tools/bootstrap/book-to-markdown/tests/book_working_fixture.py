"""Prepare independent Working and Accepted books for Review workflows."""

from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from review.model import load_input, write_json
from review.service import ReviewState


class WorkingBookFixture(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        book = {'toc': {'depth': 2}, 'chapters': [
            {'id': 'chapter', 'title': 'Example', 'markdown_file': 'example.md',
             'elements': [
                 {'id': 'first', 'type': 'prose', 'role': None, 'visible': True,
                  'pdf_regions': [{'page': 1, 'bbox': [0, 0, 10, 10]}], 'md_text': 'First part'},
                 {'id': 'second', 'type': 'prose', 'role': None, 'visible': True,
                  'pdf_regions': [{'page': 2, 'bbox': [0, 0, 10, 10]}], 'md_text': 'continues.'},
             ]}]}
        write_json(self.root / 'working/book.json', book)
        write_json(self.root / 'accepted/book.json', book)
        self.state = ReviewState(self.root)
        self.revision = load_input(self.root / 'working')[2]
        patcher = patch('review.codex_agent.REPOSITORY', self.root)
        patcher.start()
        self.addCleanup(patcher.stop)

"""Prepare a book and a fake model client for Codex editing tests."""

from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from review.model import load_input, write_json
from review.service import ReviewState


MARKDOWN = '| Pin | Name |\n| --- | --- |\n| 1 | DATA |'
HTML = '<table><tr><th>Pin</th><th>Name</th></tr><tr><td>1</td><td>DATA</td></tr></table>'


class CodexEditFixture(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.element = {'id': 'selected', 'type': 'table', 'role': None, 'visible': True,
                        'pdf_regions': [{'page': 1, 'bbox': [10, 10, 190, 70]}],
                        'table_format': 'markdown', 'md_text': MARKDOWN}
        book = {'toc': {'depth': 2}, 'chapters': [{'id': 'c', 'title': 'Example',
                'markdown_file': 'example.md', 'elements': [self.element,
                {'id': 'other', 'type': 'prose', 'role': None, 'pdf_regions': [], 'md_text': 'Keep this.'}]}]}
        write_json(self.root / 'working/book.json', book)
        write_json(self.root / 'accepted/book.json', book)
        pages = self.root / 'pdf/pages'
        pages.mkdir(parents=True)
        Image.new('RGB', (200, 100), 'white').save(pages / 'page_0001.png')
        self.state = ReviewState(self.root)
        self.command = {'id': 'selected', 'instruction': 'Convert to HTML', 'format_mode': 'allow_change',
                        'expected_revision': load_input(self.root / 'working')[2]}
        self.response = {'id': 'selected', 'type': 'table', 'format': 'html', 'text': HTML}
        # Keep diagnostic output inside the test's disposable directory.
        patcher = patch('review.codex_edit.REPOSITORY', self.root)
        patcher.start()
        self.addCleanup(patcher.stop)

    def client(self, response, callback=None):
        owner = self
        class Client:
            def __init__(self, config, **kwargs):
                owner.assertEqual(kwargs['stage'], 'book_codex_edit')
            def __enter__(self):
                return self
            def __exit__(self, *args):
                pass
            def generate_json(self, prompt, image_path=None, validator=None):
                owner.assertIn('The element ID identifies its record', prompt)
                owner.assertNotIn('Keep this.', prompt)
                owner.assertIsNotNone(image_path)
                if callback:
                    callback()
                validator(response)
                return response
        return Client

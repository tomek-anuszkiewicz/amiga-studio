"""Check that character geometry preserves PDF block identity and text."""

from pathlib import Path
import sys
import unittest
import pymupdf

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools/bootstrap/pdf-to-markdown'))
from common.pdf_geometry import text_blocks


class PdfGeometryTests(unittest.TestCase):
    def test_character_extraction_preserves_block_identity_and_text(self):
        with pymupdf.open() as document:
            page = document.new_page()
            page.insert_text((50, 50), 'ADDA\nAdd Address\nEffective Address field')
            page.set_rotation(90)
            original = text_blocks(page)
            detailed = text_blocks(page, character_geometry=True)
            self.assertTrue(detailed)
            for block in detailed:
                self.assertEqual(len(block['char_bboxes']), len(block['text']))
            self.assertEqual([{k: v for k, v in b.items() if k != 'char_bboxes'}
                              for b in detailed], original)

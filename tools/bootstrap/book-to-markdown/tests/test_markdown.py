"""Check math entity normalization in Book Review Markdown."""

from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools/bootstrap/book-to-markdown'))
from review.markdown import normalize_math_angle_entities


class MarkdownTests(unittest.TestCase):
    def test_math_entity_normalization_uses_the_parsed_occurrence(self):
        formula = '$&lt;x&gt;$'
        for prefix in (f'<table><tr><td>{formula}</td></tr></table>\n\n',
                       f'<!-- {formula} -->\n\n',
                       f'[label]({formula}) ',
                       f'<a title="{formula}">label</a> '):
            with self.subTest(prefix=prefix):
                self.assertEqual(normalize_math_angle_entities(prefix + formula), prefix + '$<x>$')

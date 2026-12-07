"""Check math entity normalization in Book Review Markdown."""

from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools/bootstrap/book-to-markdown'))
from review.markdown import format_html_table, normalize_math_angle_entities


class MarkdownTests(unittest.TestCase):
    def test_math_entity_normalization_uses_the_parsed_occurrence(self):
        formula = '$&lt;x&gt;$'
        for prefix in (f'<table><tr><td>{formula}</td></tr></table>\n\n',
                       f'<!-- {formula} -->\n\n',
                       f'[label]({formula}) ',
                       f'<a title="{formula}">label</a> '):
            with self.subTest(prefix=prefix):
                self.assertEqual(normalize_math_angle_entities(prefix + formula), prefix + '$<x>$')

    def test_formatter_keeps_cell_content_and_references(self):
        text = '<table><tr><td> A  <br>B </td><td>{{text page=1 block=0 chars=0:3}}</td></tr></table>'
        formatted = format_html_table(text)
        self.assertIn('<td> A  <br>B </td>', formatted)
        self.assertIn('<td>{{text page=1 block=0 chars=0:3}}</td>', formatted)
        self.assertEqual(formatted, format_html_table(formatted))
        nested = '<table><tr><td>bits <table><tr><td>0</td></tr></table> end</td></tr></table>'
        self.assertIn('<td>bits <table><tr><td>0</td></tr></table> end</td>',
                      format_html_table(nested))

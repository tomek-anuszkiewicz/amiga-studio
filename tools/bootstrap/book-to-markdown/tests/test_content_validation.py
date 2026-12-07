"""Check content preservation across supported Codex text and table formats."""

from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from review.content_validation import validate_content


MARKDOWN = '| Pin | Name |\n| --- | --- |\n| 1 | DATA |'
HTML = '<table><tr><th>Pin</th><th>Name</th></tr><tr><td>1</td><td>DATA</td></tr></table>'


class CodexContentTests(unittest.TestCase):
    def test_html_paragraph_boundary_does_not_join_adjacent_words(self):
        before = ('<table><tr><td><b>Reserved currently</b><p>0 = enabled</p></td></tr></table>')
        after = ('<table><tr><td>Reserved currently</td></tr>'
                 '<tr><td>0 = enabled</td></tr></table>')
        self.assertTrue(validate_content(before, after, 'html', 'html')['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, after.replace('enabled', 'disabled'), 'html', 'html')

    def test_nested_html_table_allows_layout_edit_but_preserves_cells(self):
        before = ('<table><tr><th colspan="2">Data format'
                  '<table><tr><td>Word</td><td>16</td></tr>'
                  '<tr><td colspan="2">Bits</td></tr></table></th></tr>'
                  '<tr><td>Exponent</td><td>15</td></tr></table>')
        after = before.replace('<table><tr><td>Word',
                               '<table style="margin-inline: auto"><tr><td>Word')
        self.assertTrue(validate_content(before, after, 'html', 'html')['valid'])
        spaced = after.replace('format<table', 'format\n<table')
        self.assertTrue(validate_content(before, spaced, 'html', 'html')['valid'])
        self.assertTrue(validate_content(before, after.replace('colspan="2">Bits',
                                                              'colspan="1">Bits'), 'html', 'html')['valid'])
        self.assertTrue(validate_content(before, after.replace('<tr><td colspan="2">Bits</td></tr>',
                                                              'Bits'), 'html', 'html')['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, after.replace('>16</td>', '>18</td>'), 'html', 'html')

    def test_headerless_html_preserves_delimited_math_from_markdown(self):
        before = ('|  |  |\n| --- | --- |\n'
                  '| STATE 0 | Drives $R/\\overline{W}$ high. |\n'
                  '| STATE 2 | Asserts $\\overline{AS}$ low. |')
        after = ('<table><tr><td>STATE 0</td><td>Drives R/'
                 '<span style="text-decoration: overline">W</span> high.</td></tr>'
                 '<tr><td>STATE 2</td><td>Asserts '
                 '<span style="text-decoration: overline">AS</span> low.</td></tr></table>')
        self.assertTrue(validate_content(before, after, 'markdown', 'html')['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, after.replace('>AS</span>', '>DS</span>'),
                             'markdown', 'html')

    def test_headerless_html_preserves_math_subscripts_from_markdown_legend(self):
        before = ('|  |  |  |\n| --- | --- | --- |\n'
                  '| EA | = | Effective Address |\n'
                  '| $d_8$ | = | 8-Bit Offset |\n'
                  '| $d_{16}$ | = | 16-Bit Offset |')
        after = ('<table><tr><td>EA</td><td>=</td><td>Effective Address</td></tr>'
                 '<tr><td>d<sub>8</sub></td><td>=</td><td>8-Bit Offset</td></tr>'
                 '<tr><td>d<sub>16</sub></td><td>=</td><td>16-Bit Offset</td></tr></table>')
        self.assertTrue(validate_content(before, after, 'markdown', 'html')['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, after.replace('d<sub>8</sub>', 'd8'), 'markdown', 'html')
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before.replace('$d_8$', 'd_8').replace('$d_{16}$', 'd_{16}'),
                             after, 'markdown', 'html')

    def test_markdown_html_and_csv_preserve_cells(self):
        self.assertTrue(validate_content(MARKDOWN, HTML)['valid'])
        self.assertTrue(validate_content(HTML, 'Pin,Name\n1,DATA\n', 'html', 'csv')['valid'])
        self.assertTrue(validate_content('Xn & <ea>', 'X<sub>n</sub> &amp; &lt;ea&gt;')['valid'])
        self.assertTrue(validate_content('Alpha, Beta', '**Alpha**,\nBeta')['valid'])

    def test_changes_drops_duplicates_and_word_splitting_are_rejected(self):
        for text in ('Pin,Name\n1,DATO', 'Pin,Name\n1,', 'Pin,Name\n1,DATA DATA', 'Pin,Name\n1,DA TA'):
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, 'changed content'):
                validate_content(MARKDOWN, text, 'markdown', 'csv')
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content('Alpha Beta', 'AlphaBeta')

    def test_same_text_can_move_between_cells_and_change_spans(self):
        before = '<table><tr><td>A B</td><td>C</td></tr></table>'
        for after in ('<table><tr><td>A</td><td>B C</td></tr></table>',
                      '<table><tr><td colspan="2">A B</td><td>C</td></tr></table>'):
            self.assertTrue(validate_content(before, after, 'html', 'html')['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, '<table><tr><td>A</td><td>C</td></tr></table>', 'html', 'html')

    def test_reordering_requires_explicit_permission_and_preserves_repetitions(self):
        before = '<table><tr><td>00</td><td>02</td><td>00</td></tr></table>'
        after = '<table><tr><td>00</td><td>00</td><td>02</td></tr></table>'
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, after, 'html', 'html')
        self.assertTrue(validate_content(before, after, 'html', 'html', allow_reorder=True)['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, after.replace('<td>00</td>', '<td>02</td>', 1),
                             'html', 'html', allow_reorder=True)

    def test_listed_additions_are_limited_to_named_tokens(self):
        before = '00 02'
        self.assertTrue(validate_content(before, 'x 00 02', 'text', 'text',
                                         allowed_additions=['x'])['valid'])
        for after in ('x 00 02 y', 'x 02 00', 'x 00'):
            with self.subTest(after=after), self.assertRaisesRegex(ValueError, 'changed content'):
                validate_content(before, after, 'text', 'text', allowed_additions=['x'])
        self.assertTrue(validate_content(before, 'x 02 00', 'text', 'text',
                                         allow_reorder=True, allowed_additions=['x'])['valid'])
        self.assertTrue(validate_content(before, 'x x 00 02', 'text', 'text',
                                         allowed_additions=['x'])['valid'])
        self.assertTrue(validate_content('x 00', 'x x 00', 'text', 'text',
                                         allowed_additions=['x'])['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, 'X 00 02', 'text', 'text', allowed_additions=['x'])

    def test_html_column_layout_markup_is_not_content(self):
        before = '<table><tr><td>A</td><td>B</td></tr></table>'
        after = ('<table><colgroup><col><col span="2" style="width: 25%"></colgroup>'
                 '<tr><td>A</td><td>B</td></tr></table>')
        self.assertTrue(validate_content(before, after, 'html', 'html')['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, after.replace('>B</td>', '>C</td>'), 'html', 'html')

    def test_removes_decorative_dash_column_and_edits_punctuation(self):
        before = ('<table><tr><td>RR</td><td>—</td><td>Rerun flag, value 0.</td></tr>'
                  '<tr><td>IF</td><td>—</td><td>Instruction-fetch.</td></tr></table>')
        after = ('<table><tr><td>RR</td><td>Rerun flag value 0</td></tr>'
                 '<tr><td>IF</td><td>Instruction fetch</td></tr></table>')
        self.assertTrue(validate_content(before, after, 'html', 'html')['valid'])
        with self.assertRaisesRegex(ValueError, 'changed content'):
            validate_content(before, after.replace('value 0', 'value 1'), 'html', 'html')
        with self.assertRaises(ValueError):
            validate_content(before, after.replace('<td>IF</td>', '<td>IF</td><td>new</td>'),
                             'html', 'html')

    def test_non_decorative_table_columns_can_change_without_losing_text(self):
        before = ('<table><tr><td>A</td><td>—</td><td>First</td></tr>'
                  '<tr><td>B</td><td>value</td><td>Second</td></tr></table>')
        after = ('<table><tr><td>A</td><td>First</td></tr>'
                 '<tr><td>B</td><td>value</td><td>Second</td></tr></table>')
        self.assertTrue(validate_content(before, after, 'html', 'html')['valid'])

    def test_html_conversion_rejects_unrendered_math(self):
        before = '|  |  |\n| --- | --- |\n| STATE 0 | Drives $R/\\overline{W}$ high. |'
        html = '<table><tr><td>STATE 0</td><td>Drives $R/\\overline{W}$ high.</td></tr></table>'
        converted = ('<table><tr><td>STATE 0</td><td>Drives '
                     'R/<span style="text-decoration: overline">W</span> high.</td></tr></table>')
        with self.assertRaisesRegex(ValueError, 'math'):
            validate_content(before, html, 'markdown', 'html')
        self.assertTrue(validate_content(before, converted, 'markdown', 'html')['valid'])

    def test_existing_html_table_can_repair_unrendered_math(self):
        before = '<table><tr><td>R/$\\overline{\\mathrm{W}}$</td></tr></table>'
        after = ('<table><tr><td>R/'
                 '<span style="text-decoration: overline">W</span></td></tr></table>')
        self.assertTrue(validate_content(before, after, 'html', 'html')['valid'])
        with self.assertRaisesRegex(ValueError, 'math'):
            validate_content(before, before, 'html', 'html')
        hex_values = '<table><tr><td>$FF or $00</td></tr></table>'
        self.assertTrue(validate_content(hex_values, hex_values, 'html', 'html')['valid'])

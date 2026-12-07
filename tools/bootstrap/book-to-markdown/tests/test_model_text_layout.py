"""Check titles, headings and Markdown output in the book model."""

from pathlib import Path
import sys
import tempfile
import unittest
from markdown_it import MarkdownIt

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools/bootstrap/book-to-markdown'))
from review.markdown import callout_plugin
from review.model import element_markdown, export_markdown, load_input, set_element_type, toc_markdown, write_json


class BookTextLayoutTests(unittest.TestCase):
    def test_chapter_display_title_tracks_first_visible_contents_entry(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            book = {'toc': {'depth': 2}, 'chapters': [{'id': 'c', 'title': 'Original cover',
                'markdown_file': 'chapter.md', 'elements': [
                    {'id': 'cover', 'type': 'heading', 'heading_level': 1,
                     'md_text': '# Original cover', 'visible': False, 'role': None, 'pdf_regions': []},
                    {'id': 'section', 'type': 'heading', 'heading_level': 1,
                     'md_text': '# **SECTION 1 OVERVIEW**', 'role': None, 'pdf_regions': []},
                    {'id': 'detail', 'type': 'heading', 'heading_level': 2,
                     'md_text': '## 1.1 Details', 'role': None, 'pdf_regions': []}]}]}
            write_json(root / 'working/book.json', book)
            loaded, _, _ = load_input(root / 'working')
            self.assertEqual(loaded['chapters'][0]['toc_title'], 'SECTION 1 OVERVIEW')
            self.assertEqual(loaded['chapters'][0]['resolved_title'], 'Original cover')
            book['chapters'][0]['elements'][1]['visible'] = False
            write_json(root / 'working/book.json', book)
            loaded, _, _ = load_input(root / 'working')
            self.assertEqual(loaded['chapters'][0]['toc_title'], '1.1 Details')
            book['toc']['depth'] = 1
            write_json(root / 'working/book.json', book)
            loaded, _, _ = load_input(root / 'working')
            self.assertIsNone(loaded['chapters'][0]['toc_title'])
            self.assertNotIn('toc_title', (root / 'working/book.json').read_text(encoding='utf-8'))

    def test_generated_contents_links_to_obsidian_heading_blocks(self):
        book = {'toc': {'depth': 2}, 'chapters': [{'id': 'chapter', 'title': 'Example',
            'markdown_file': 'Example Chapter (1).md', 'elements': [
                {'id': 'heading-1', 'type': 'heading', 'heading_level': 1,
                 'md_text': '# Overview', 'pdf_regions': [], 'role': None}]}]}
        contents = toc_markdown(book)
        self.assertIn('[[Example Chapter (1).md#^element-heading--1|Overview]]', contents)
        with tempfile.TemporaryDirectory() as temporary:
            destination = Path(temporary)
            export_markdown(book, destination)
            self.assertIn('# Overview ^element-heading--1',
                          (destination / 'Example Chapter (1).md').read_text(encoding='utf-8'))

    def test_line_break_formatting_preserves_existing_markdown_structure(self):
        parser = MarkdownIt('commonmark', {'html': True}).enable('table')
        cases = [
            ('heading', '# SECTION 1 \nOVERVIEW \n'),
            ('prose', '- First\n- Second\n'),
            ('table', '| X | N |\n| --- | --- |\n| carry | undefined |\n'),
            ('code_block', '```text\nX  N\n1  0\n```\n'),
            ('prose', '`first\nsecond`\n'),
            ('prose', 'First  \nSecond\\\nThird\n'),
            ('prose', '$$\na + b\nc + d\n$$\n'),
            ('prose', '<table>\n<tr><td>X</td></tr>\n</table>\n'),
        ]
        for kind, text in cases:
            with self.subTest(kind=kind, text=text):
                element = {'type': kind, 'resolved_md_text': text, 'heading_level': 1, 'role': None}
                self.assertEqual(parser.render(element_markdown(element)), parser.render(text))

    def test_note_role_stays_plain_while_callout_is_highlighted(self):
        source = ('Notes:\n1. First qualification.\n'
                  '2. Check $\\overline{\\mathrm{AS}}$.')
        labeled = {'id': 'labeled', 'type': 'prose', 'role': 'note', 'md_text': source}
        callout_source = '> [!NOTE] NOTE\n>\n> A source advisory.'
        callout = {'id': 'callout', 'type': 'callout', 'role': None, 'md_text': callout_source}
        self.assertEqual(element_markdown(labeled), source)
        self.assertEqual(element_markdown(callout), callout_source)
        parser = MarkdownIt('commonmark', {'html': True}).use(callout_plugin)
        self.assertNotIn('<blockquote', parser.render(element_markdown(labeled)))
        self.assertIn('class="markdown-callout"', parser.render(element_markdown(callout)))
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            book = {'toc': {'depth': 2}, 'chapters': [
                {'id': 'c', 'title': 'Notes', 'markdown_file': 'notes.md',
                 'elements': [labeled, callout]}]}
            export_markdown(book, root)
            exported = (root / 'notes.md').read_text(encoding='utf-8')
            self.assertIn(source, exported)
            self.assertIn(callout_source, exported)
        self.assertEqual(labeled['md_text'], source)
        self.assertEqual(callout['md_text'], callout_source)

    def test_existing_table_descriptions_render_below_html_csv_and_asset_tables(self):
        for table in [
            {'type': 'table', 'md_text': '<table><tr><td>A</td></tr></table>'},
            {'type': 'table', 'table_format': 'csv', 'text_format': 'csv',
             'md_text': 'Name,Value\nA,1'},
            {'type': 'table', 'id': 'table_asset', 'asset': 'assets/table.png'},
        ]:
            with self.subTest(table=table):
                table['description'] = 'The A row has value 1.'
                rendered = element_markdown(table)
                self.assertIn('<details>\n<summary>Table description</summary>\n\n'
                              '```text\nThe A row has value 1.\n```\n\n</details>', rendered)
                self.assertTrue(rendered.endswith('</details>'))

    def test_changing_fenced_code_to_prose_removes_only_outer_fence(self):
        reference = '{{text page=83 block=14 chars=0:27}}'
        element = {'type': 'code_block', 'md_text': f'```text\n{reference}\n```',
                   'resolved_md_text': '```text\noldEnable = SetJanusEnable\n```'}
        set_element_type(element, 'prose')
        self.assertEqual(element['md_text'], reference)
        self.assertEqual(element['resolved_md_text'], 'oldEnable = SetJanusEnable')
        self.assertFalse(element_markdown(element).startswith('```'))

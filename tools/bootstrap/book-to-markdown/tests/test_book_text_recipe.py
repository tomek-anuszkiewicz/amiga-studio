"""Check how rendered Book Review pages and exports use resolved source text."""

from pathlib import Path
import sys
import tempfile
import unittest
from markdown_it import MarkdownIt

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools/bootstrap/book-to-markdown'))
from review.text_recipe import resolve_template, source_reference
from review.model import element_markdown, export_markdown, import_book, load_input, set_heading_level, toc_markdown, write_json
from review.service import replace_accepted
from review.render import Renderer


class TextRecipeTest(unittest.TestCase):
    def test_generated_contents_use_plain_heading_labels(self):
        book = {'toc': {'depth': 2}, 'chapters': [{'id': 'c', 'title': 'Example',
            'markdown_file': 'example.md', 'elements': [{'id': 'h', 'type': 'heading',
            'heading_level': 2, 'md_text': '## **INITIALIZE COMM PORT** (AH = 00H)',
            'pdf_regions': [], 'role': None}]}]}
        self.assertIn('|INITIALIZE COMM PORT (AH = 00H)]]', toc_markdown(book))
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            renderer = Renderer()
            try:
                snapshot = renderer.render(root, book, {}, 'plain-contents-label')
                contents = root / snapshot['render']['chapters'][0]['document']
                self.assertIn('>INITIALIZE COMM PORT (AH = 00H)</a>',
                              contents.read_text(encoding='utf-8'))
            finally:
                renderer.close()

    def test_import_normalizes_math_angle_entities_before_source_alignment(self):
        formula = r'**Operation:** $&lt; ea &gt; \rightarrow \mathrm{An}$'
        mixed = ('&lt; outside &gt; `$&lt; code &gt;$`\n\n'
                 '$$\n&#60; x &#x3e;\n$$\n\n'
                 '| Value |\n| --- |\n| $\\|x\\| &lt; y$ |\n\n'
                 '```text\n$&lt; code &gt;$\n```')
        prepared = [formula, mixed, '$&lt; code &gt;$', '$&lt; code &gt;$',
                    '<table><tr><td>&lt; ea &gt;</td></tr></table>',
                    'Heading $&lt; ea &gt;$', '# Heading $&lt; ea &gt;$']
        expected = [r'**Operation:** $< ea > \rightarrow \mathrm{An}$',
                    mixed.replace('&#60;', '<').replace('&#x3e;', '>').replace(
                        r'$\|x\| &lt; y$', r'$\|x\| < y$'), *prepared[2:5],
                    '# Heading $< ea >$', '# Heading $< ea >$']
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            workspace = root / 'pdf-to-markdown'
            write_json(workspace / 'stage_status.json',
                       {stage: {'status': 'success'} for stage in ('02', '06', '07', '08')})
            source = 'Operation: ea An outside code x Value y Heading'
            blocks = [{'block_id': 0, 'text': source, 'bbox': [0, 0, 100, 10],
                       'char_bboxes': [[0, 0, 100, 10]] * len(source)}]
            write_json(workspace / '02_preprocess/page_0001.json',
                       {'page': 1, 'page_id': 'page_0001', 'blocks': blocks,
                        'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]}})
            input_path = workspace / '08_proofreading/page_0001_segments.json'
            write_json(input_path, {'page': 1, 'segments': [
                {'segment_id': f'element-{index}', 'type': kind, 'role': None,
                 'bbox': [0, 0, 100, 10], 'md_text': text}
                for index, (kind, text) in enumerate(zip(
                    ('table', 'prose', 'code_block', 'preformatted_text', 'table', 'heading', 'heading'), prepared))]})
            original = input_path.read_bytes()
            imported = import_book(root)
            self.assertEqual([e['resolved_md_text'] for e in imported['chapters'][0]['elements']], expected)
            self.assertEqual(input_path.read_bytes(), original)
            loaded, assets, fingerprint = load_input(root / 'working')
            for element, text in zip(loaded['chapters'][0]['elements'], expected):
                self.assertEqual(element['resolved_md_text'], text)
                self.assertEqual(resolve_template(element['md_text'], {1: blocks}), text)
                self.assertIn('{{text ', element['md_text'])
            export_markdown(loaded, root / 'working')
            exported = (root / 'working' / loaded['chapters'][0]['resolved_markdown_file']).read_text(encoding='utf-8')
            self.assertIn(expected[0], exported)
            renderer = Renderer()
            try:
                snapshot = renderer.render(root / 'working', loaded, assets, fingerprint)
                document = root / 'working' / snapshot['render']['chapters'][1]['document']
                self.assertIn('class="katex"', document.read_text(encoding='utf-8'))
                self.assertEqual(renderer.page.locator('.katex-error').count(), 0)
            finally:
                renderer.close()

    def test_source_lines_remain_visible_in_preview_and_export(self):
        source = "X — Set the same as the carry bit. \nN — Undefined. \nZ — Unchanged if zero. \n"
        element = {"id": "flags", "type": "prose", "role": "legend", "resolved_md_text": source}
        markdown = element_markdown(element)
        parser = MarkdownIt('commonmark', {'html': True})
        self.assertEqual(parser.render(markdown).count('<br'), 2)
        self.assertEqual(element['resolved_md_text'], source)
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            book = {'toc': {'depth': 2}, 'chapters': [
                {'id': 'c', 'title': 'Flags', 'markdown_file': 'flags.md', 'elements': [element]}]}
            export_markdown(book, root)
            self.assertEqual(parser.render((root / 'flags.md').read_text(encoding='utf-8')).count('<br'), 2)
            renderer = Renderer()
            try:
                snapshot = renderer.render(root, book, {}, 'line-break-regression')
                document = root / snapshot['render']['chapters'][1]['document']
                self.assertEqual(document.read_text(encoding='utf-8').count('<br'), 2)
            finally:
                renderer.close()

    def test_render_accept_edit_and_changed_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            blocks = [{"block_id": 1, "text": "Heading {x}\n"}]
            template = '# ' + source_reference(1, 1, 0, len(blocks[0]['text']))
            page_path = root / 'pdf-to-markdown/02_preprocess/page_0001.json'
            write_json(page_path, {'blocks': blocks})
            metadata_page = root / 'pdf-to-markdown/02_preprocess/page_0002.json'
            write_json(metadata_page, {'blocks': [{'block_id': 0, 'text': 'chapter'}]})
            name_template = '{{text page=2 block=0 chars=0:7}}'
            book = {'toc': {'depth': 2},
                    'source_cleanup_exceptions': [{
                        'anchor': 'a' * 64, 'element_id': 'h', 'field': 'md_text',
                        'literal': 'Q', 'note': 'OCR text differs from the page image.'}],
                    'chapters': [{'id': 'c', 'title': 'Title ' + name_template,
                    'markdown_file': name_template + '.md',
                    'elements': [{'id': 'h', 'type': 'heading', 'heading_level': 1,
                    'pdf_regions': [], 'md_text': template, 'role': None}]}]}
            write_json(root / 'working/book.json', book)
            loaded, assets, fingerprint = load_input(root / 'working')
            renderer = Renderer()
            try:
                snapshot = renderer.render(root / 'working', loaded, assets, fingerprint, None)
                replace_accepted(root, snapshot)
            finally:
                renderer.close()
            accepted, _, _ = load_input(root / 'accepted')
            self.assertEqual(accepted['source_cleanup_exceptions'], book['source_cleanup_exceptions'])
            self.assertEqual(accepted['chapters'][0]['resolved_title'], 'Title chapter')
            self.assertEqual(accepted['chapters'][0]['resolved_markdown_file'], 'chapter.md')
            export_markdown(accepted, root / 'accepted')
            self.assertTrue((root / 'accepted/chapter.md').exists())
            self.assertIn('[[chapter.md#^element-h|Heading {x}]]',
                          (root / 'accepted/table-of-contents.md').read_text(encoding='utf-8'))
            self.assertEqual(accepted['chapters'][0]['elements'][0]['resolved_md_text'], '# Heading {x}\n')
            raw = (root / 'accepted/book.json').read_text(encoding='utf-8')
            self.assertNotIn('resolved_md_text', raw)
            self.assertNotIn('resolved_title', raw)
            self.assertNotIn('resolved_markdown_file', raw)
            self.assertIn(name_template, raw)
            self.assertNotIn('text_source', raw)
            self.assertNotIn('md_text_format', raw)
            heading = loaded['chapters'][0]['elements'][0]
            set_heading_level(heading, 3)
            write_json(root / 'working/book.json', loaded)
            loaded, _, _ = load_input(root / 'working')
            self.assertEqual(element_markdown(loaded['chapters'][0]['elements'][0]), '### Heading {x}\n')
            write_json(metadata_page, {'blocks': [{'block_id': 0, 'text': '../oops'}]})
            with self.assertRaisesRegex(ValueError, 'bundle-local'):
                load_input(root / 'working')
            write_json(metadata_page, {'blocks': [{'block_id': 0, 'text': 'chapter'}]})
            write_json(page_path, {'blocks': [{'block_id': 1, 'text': 'Changed'}]})
            with self.assertRaisesRegex(ValueError, 'range is outside'):
                load_input(root / 'working')


if __name__ == "__main__":
    unittest.main()

"""Check which edits the Codex command applies to the selected Working element."""

from http.server import ThreadingHTTPServer
from pathlib import Path
import re
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch
from PIL import Image
from browser_session import browser_page

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from review.codex_edit import run_command
from review.content_validation import validate_content
from review.markdown import PARSER, format_html_table
from review.model import element_markdown, load_input, write_json
from review.service import Handler, ReviewState


MARKDOWN = '| Pin | Name |\n| --- | --- |\n| 1 | DATA |'
HTML = '<table><tr><th>Pin</th><th>Name</th></tr><tr><td>1</td><td>DATA</td></tr></table>'


class CodexCommandTests(unittest.TestCase):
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

    def test_replaces_selected_element_and_preserves_accepted(self):
        accepted = (self.root / 'accepted/book.json').read_bytes()
        result = run_command(self.state, self.command, client_factory=self.client(self.response))
        book, _, _ = load_input(self.root / 'working')
        selected, other = book['chapters'][0]['elements']
        self.assertEqual(selected['resolved_md_text'], format_html_table(HTML))
        self.assertEqual(selected['id'], 'selected')
        self.assertEqual(other['resolved_md_text'], 'Keep this.')
        self.assertEqual((self.root / 'accepted/book.json').read_bytes(), accepted)
        self.assertTrue(result['validation']['valid'])

    def test_html_table_formatting_keeps_source_references_out_of_markup_parsing(self):
        reference = '{{text page=1 block=1 chars=0:1}}'
        word_reference = '{{text page=1 block=2 chars=0:4}}'
        template = ('<table>\n  <tr>\n    <td>' + word_reference + '</t' + reference + '>\n'
                    '    <td>Next</td>\n  </tr>\n  <tr>\n'
                    '    <td>After</td>\n    <td>End</td>\n  </tr>\n</table>')
        page = self.root / 'pdf-to-markdown/02_preprocess/page_0001.json'
        write_json(page, {'blocks': [{'block_id': 1, 'text': 'd'},
                                    {'block_id': 2, 'text': 'Word'}]})

        def update(book):
            selected = book['chapters'][0]['elements'][0]
            selected.update(table_format='html', md_text=template,
                            resolved_md_text=template.replace(reference, 'd').replace(word_reference, 'Word'))

        self.state.mutate(load_input(self.root / 'working')[2], update)
        selected = load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]
        self.assertEqual([token.type for token in PARSER.parse(selected['resolved_md_text'])],
                         ['html_block'])
        self.assertIn(word_reference, selected['md_text'])
        self.assertFalse(any(reference in tag for tag in
                             re.findall(r'</?[A-Za-z][^>]*>', selected['md_text'])))

    def test_reordering_only_applies_when_requested(self):
        reordered = {**self.response, 'text': HTML.replace('Pin</th><th>Name', 'Name</th><th>Pin')}
        before = (self.root / 'working/book.json').read_bytes()
        with self.assertRaisesRegex(ValueError, 'changed content'):
            run_command(self.state, self.command, client_factory=self.client(reordered))
        self.assertEqual((self.root / 'working/book.json').read_bytes(), before)
        command = {**self.command, 'allow_reorder': True}
        result = run_command(self.state, command, client_factory=self.client(reordered))
        self.assertTrue(result['validation']['valid'])
        self.assertEqual(load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]['resolved_md_text'],
                         format_html_table(reordered['text']))

    def test_listed_addition_is_saved_but_unlisted_content_is_rejected(self):
        response = {**self.response, 'text': HTML.replace('</table>', '<tr><td>x</td></tr></table>')}
        before = (self.root / 'working/book.json').read_bytes()
        with self.assertRaisesRegex(ValueError, 'changed content'):
            run_command(self.state, self.command, client_factory=self.client(response))
        self.assertEqual((self.root / 'working/book.json').read_bytes(), before)
        command = {**self.command, 'allow_additions': True, 'allowed_additions': ['x']}
        with self.assertRaisesRegex(ValueError, 'changed content'):
            run_command(self.state, command, client_factory=self.client(
                {**response, 'text': response['text'].replace('x</td>', 'x y</td>')}))
        run_command(self.state, command, client_factory=self.client(response))
        selected = load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]
        self.assertEqual(selected['resolved_md_text'], format_html_table(response['text']))
        self.assertIn('x', selected['md_text'])

    def test_addition_permission_requires_a_nonempty_list(self):
        with self.assertRaisesRegex(ValueError, 'Enable additions'):
            run_command(self.state, {**self.command, 'allow_additions': True},
                        client_factory=self.client(self.response))
        with self.assertRaisesRegex(ValueError, 'Enable additions'):
            run_command(self.state, {**self.command, 'allowed_additions': ['x']},
                        client_factory=self.client(self.response))

    def test_preserve_format_rejects_html_table_even_when_declared_markdown(self):
        before = (self.root / 'working/book.json').read_bytes()
        command = {key: value for key, value in self.command.items() if key != 'format_mode'}
        with self.assertRaisesRegex(ValueError, 'format'):
            run_command(self.state, command, client_factory=self.client(self.response))
        disguised = {**self.response, 'format': 'markdown'}
        with self.assertRaisesRegex(ValueError, 'HTML table'):
            run_command(self.state, command, client_factory=self.client(disguised))
        reverse_disguise = {**self.response, 'text': MARKDOWN}
        with self.assertRaisesRegex(ValueError, 'without HTML table markup'):
            run_command(self.state, self.command, client_factory=self.client(reverse_disguise))
        self.assertEqual((self.root / 'working/book.json').read_bytes(), before)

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

    def test_bad_content_id_or_stale_result_never_saves(self):
        before = (self.root / 'working/book.json').read_bytes()
        for changes in ({'text': HTML.replace('DATA', 'DATO')}, {'id': 'other'}, {'asset': 'bad.png'}):
            with self.assertRaises(ValueError):
                run_command(self.state, self.command, client_factory=self.client({**self.response, **changes}))
            self.assertEqual((self.root / 'working/book.json').read_bytes(), before)
        def concurrent_edit():
            self.state.markdown({'id': 'other', 'text': 'Manual edit.', 'expected_revision': self.command['expected_revision']})
        with self.assertRaisesRegex(ValueError, 'Working changed'):
            run_command(self.state, self.command, client_factory=self.client(self.response, concurrent_edit))
        book, _, _ = load_input(self.root / 'working')
        self.assertEqual(book['chapters'][0]['elements'][0]['resolved_md_text'], MARKDOWN)
        self.assertEqual(book['chapters'][0]['elements'][1]['resolved_md_text'], 'Manual edit.')

    def test_table_to_graphic_retains_text_then_returns_to_csv(self):
        response = {'id': 'selected', 'type': 'graphic', 'format': 'markdown', 'text': MARKDOWN}
        run_command(self.state, self.command, client_factory=self.client(response))
        book, assets, revision = load_input(self.root / 'working')
        element = book['chapters'][0]['elements'][0]
        self.assertEqual(element['resolved_md_text'], MARKDOWN)
        self.assertIn(element['asset'], assets)
        self.assertEqual(element['pdf_regions'], self.element['pdf_regions'])
        response.update(type='table', format='csv', text='Pin,Name\n1,DATA\n')
        run_command(self.state, {**self.command, 'expected_revision': revision}, client_factory=self.client(response))
        element = load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]
        self.assertNotIn('asset', element)
        self.assertTrue(element_markdown(element).startswith('```csv\n'))

    def test_preserves_existing_references_and_uses_ocr_for_textless_graphic(self):
        reference = '{{text page=1 block=0 chars=0:3}}'
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'Pin Name 1 DATA\n', 'bbox': [10, 10, 190, 70],
                                'char_bboxes': [[20, 20, 30, 30]] * 16}],
                    'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]}})
        book, _, _ = load_input(self.root / 'working')
        book['chapters'][0]['elements'][0]['md_text'] = MARKDOWN.replace('Pin', reference)
        write_json(self.root / 'working/book.json', book)
        self.command['expected_revision'] = load_input(self.root / 'working')[2]
        run_command(self.state, self.command, client_factory=self.client(self.response))
        book, _, _ = load_input(self.root / 'working')
        self.assertIn(reference, book['chapters'][0]['elements'][0]['md_text'])
        graphic = book['chapters'][0]['elements'][0]
        graphic['type'] = 'graphic'
        graphic.pop('md_text')
        graphic.pop('resolved_md_text')
        write_json(self.root / 'working/book.json', book)
        self.command['expected_revision'] = load_input(self.root / 'working')[2]
        run_command(self.state, self.command, client_factory=self.client(self.response))
        result = load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]
        self.assertEqual(result['type'], 'table')
        self.assertEqual(result['resolved_md_text'], format_html_table(HTML))

    def test_ui_command_uses_real_endpoint_and_reports_rejection(self):
        # Rendering and server exercise the real command; only inference is offline.
        server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        server.daemon_threads = True
        server.state = self.state
        threading.Thread(target=server.serve_forever, daemon=True).start()
        rendering = threading.Thread(target=self.state.render_loop, daemon=True)
        rendering.start()
        try:
            with patch('review.codex_edit.CodexClient', self.client(self.response)):
                with browser_page(viewport={'width': 1600, 'height': 950}) as page:
                    errors = []
                    page.on('pageerror', lambda e: errors.append(str(e)))
                    page.goto(f'http://127.0.0.1:{server.server_port}')
                    page.wait_for_function('state?.can_accept && !loading')
                    page.evaluate('openCodex("element", "selected")')
                    page.locator('#codex-instruction').fill('Convert this table to HTML')
                    self.assertEqual(page.locator('#codex-format-mode').input_value(), 'preserve')
                    self.assertFalse(page.locator('#codex-allow-reorder').is_checked())
                    self.assertFalse(page.locator('#codex-allow-additions').is_checked())
                    self.assertTrue(page.locator('#codex-additions-section').is_hidden())
                    punctuation = 'You may still change dashes, commas, periods and spacing.'
                    preview = page.locator('#codex-format-guidance').input_value()
                    self.assertNotIn('allowed above', preview.lower())
                    self.assertEqual([part.count(punctuation) for part in preview.split('\n\n')], [0, 1, 1])
                    self.assertEqual(preview,
                                     self.state.status()['codex_format_guidance']['preserve'] + '\n\n'
                                     + self.state.status()['codex_order_guidance'][False] + '\n\n'
                                     + 'Do not add new words, numbers or symbols. ' + punctuation)
                    page.locator('#codex-format-mode').select_option('allow_change')
                    page.locator('#codex-allow-reorder').check()
                    page.locator('#codex-allow-additions').check()
                    page.locator('#codex-allowed-additions').fill('x')
                    preview = page.locator('#codex-format-guidance').input_value()
                    self.assertNotIn('allowed above', preview.lower())
                    self.assertEqual([part.count(punctuation) for part in preview.split('\n\n')], [1, 1, 1])
                    self.assertEqual(preview,
                                     self.state.status()['codex_format_guidance']['allow_change'] + '\n\n'
                                     + self.state.status()['codex_order_guidance'][True] + '\n\n'
                                     + 'You may add only the following explicitly permitted content: x. '
                                     'You may repeat listed content where the user instruction requires it. '
                                     'Preserve all original content. Do not add any other words, numbers or symbols. '
                                     + punctuation)
                    self.response['text'] = (HTML.replace('Pin</th><th>Name', 'Name</th><th>Pin')
                                             .replace('</table>', '<tr><td>x</td></tr></table>'))
                    page.locator('#run-codex').click()
                    page.wait_for_function('!document.getElementById("codex-dialog").open && state?.can_accept && !loading')
                    self.assertEqual(load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]['table_format'], 'html')
                    self.assertEqual(load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]['resolved_md_text'],
                                     format_html_table(self.response['text']))
                    page.locator('#working [data-element="selected"]').click(button='right')
                    page.locator('#menu-split').click()
                    self.assertEqual(page.locator('#markdown-text').input_value(),
                                     format_html_table(self.response['text']))
                    page.locator('#cancel-markdown').click()
                    self.assertEqual(page.evaluate('state.changes.map(change => change.id)'), ['selected'])
                    self.assertFalse(page.locator('#previous').is_enabled())
                    self.assertFalse(page.locator('#next').is_enabled())
                    page.evaluate('clearSelection()')
                    self.assertFalse(page.locator('#previous').is_enabled())
                    self.assertTrue(page.locator('#next').is_enabled())
                    page.locator('#next').click()
                    self.assertEqual(page.evaluate('selected'), 'selected')
                    self.assertFalse(page.locator('#previous').is_enabled())
                    self.assertFalse(page.locator('#next').is_enabled())
                    self.response['text'] = HTML.replace('DATA', 'DATO')
                    before = (self.root / 'working/book.json').read_bytes()
                    page.evaluate('openCodex("element", "selected")')
                    self.assertFalse(page.locator('#codex-allow-reorder').is_checked())
                    self.assertFalse(page.locator('#codex-allow-additions').is_checked())
                    page.locator('#codex-instruction').fill('Convert again')
                    page.locator('#run-codex').click()
                    page.locator('#codex-error').wait_for(state='visible')
                    self.assertIn('changed content', page.locator('#codex-error').inner_text())
                    self.assertEqual((self.root / 'working/book.json').read_bytes(), before)
                    self.assertFalse(errors)
        finally:
            self.state.stopping.set()
            with self.state.condition:
                self.state.condition.notify_all()
            server.shutdown()
            server.server_close()
            rendering.join(20)

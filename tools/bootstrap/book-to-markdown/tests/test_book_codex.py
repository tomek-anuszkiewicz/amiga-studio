"""Check that Book Review saves and displays Codex edits."""

from http.server import ThreadingHTTPServer
import re
import threading
from unittest.mock import patch

from browser_session import browser_page
from codex_edit_fixture import CodexEditFixture, HTML
from review.markdown import PARSER, format_html_table
from review.model import load_input, write_json
from review.service import Handler


class CodexCommandTests(CodexEditFixture):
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

"""Check which edits the Codex command applies to the selected Working element."""

from codex_edit_fixture import CodexEditFixture, HTML, MARKDOWN
from review.codex_edit import run_command
from review.markdown import format_html_table
from review.model import element_markdown, load_input, write_json


class CodexCommandTests(CodexEditFixture):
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

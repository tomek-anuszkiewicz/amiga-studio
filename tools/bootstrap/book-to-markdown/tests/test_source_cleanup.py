"""Check source matching, reconciliation and previewed Working book changes."""

from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from review.model import load_input, read_json, write_json
from review.source_cleanup import preview, reconcile_working
from book_working_fixture import WorkingBookFixture


class SourceCleanupTests(unittest.TestCase):
    def test_accepted_literal_is_not_a_pending_cleanup_finding(self):
        with tempfile.TemporaryDirectory() as temporary:
            workspace = Path(temporary)
            write_json(workspace / '02_preprocess/page_0001.json',
                       {'blocks': [{'block_id': 0, 'text': 'Source'}]})
            book = {'chapters': [{'id': 'c', 'title': 'Source', 'elements': [
                {'id': 'e', 'type': 'prose', 'role': None,
                 'md_text': '{{text page=1 block=0 chars=0:6}} '
                            '{{accepted text="Vision"}} Raw',
                 'pdf_regions': [{'page': 1, 'bbox': [0, 0, 10, 10]}]}]}]}
            findings = [item for item in preview(book, workspace) if item['element_id'] == 'e']
            self.assertEqual([item['literal'] for item in findings], ['Raw'])

    def test_reconciliation_does_not_take_an_earlier_exact_word_for_a_local_typo(self):
        with tempfile.TemporaryDirectory() as temporary:
            workspace = Path(temporary)
            source = 'information and detailed infonnation on'
            write_json(workspace / '02_preprocess/page_0001.json',
                       {'blocks': [{'block_id': 0, 'text': source}]})
            template = ('{{text page=1 block=0 chars=16:24}} '
                        '{{accepted text="information"}} '
                        '{{text page=1 block=0 chars=37:39}}')
            book = {'toc': {'depth': 2}, 'chapters': [{'id': 'c', 'title': 'Example',
                'markdown_file': 'example.md', 'elements': [{'id': 'p', 'type': 'prose',
                'md_text': template, 'pdf_regions': [{'page': 1, 'bbox': [0, 0, 10, 10]}],
                'role': None}]}]}
            reconcile_working(book, {'chapters': []}, workspace)
            result = book['chapters'][0]['elements'][0]['md_text']
            self.assertIn('{{accepted text="information"}}', result)
            self.assertNotIn('chars=0:11', result)


class WorkingSourceCleanupTests(WorkingBookFixture):
    def test_deterministic_cleanup_previews_before_selected_working_change(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'LINE DRAW: BLTADAT is used.'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['pdf_regions'][0]['page'] = 2
        book['chapters'][0]['elements'][0]['md_text'] = 'LINE DRAW:.'
        write_json(self.root / 'working/book.json', book)
        self.revision = load_input(self.root / 'working')[2]
        accepted = (self.root / 'accepted/book.json').read_bytes()
        working = (self.root / 'working/book.json').read_bytes()
        report = self.state.preview_source_cleanup({'expected_revision': self.revision})
        match = next(item for item in report['findings'] if item['element_id'] == 'first')
        self.assertEqual((match['status'], match['page'], match['source_text']),
                         ('matched', 1, 'LINE DRAW:'))
        self.assertEqual((self.root / 'working/book.json').read_bytes(), working)
        self.assertEqual((self.root / 'accepted/book.json').read_bytes(), accepted)
        key = match['id']
        self.state.apply_source_cleanup({'expected_revision': self.revision, 'selections': [key]})
        updated = load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]
        self.assertEqual(updated['md_text'], '{{text page=1 block=0 chars=0:10}}')
        self.assertEqual(updated['resolved_md_text'], 'LINE DRAW:')
        self.assertEqual((self.root / 'accepted/book.json').read_bytes(), accepted)

    def test_deterministic_cleanup_reports_repeated_source_as_ambiguous(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'LINE DRAW: LINE DRAW:'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = 'LINE DRAW:.'
        findings = preview(book, self.root / 'pdf-to-markdown')
        first = next(item for item in findings if item['element_id'] == 'first')
        self.assertEqual(first['status'], 'ambiguous')

    def test_source_cleanup_accepts_one_explained_exception_without_hiding_another(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'ADD '}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=0 chars=0:3}}Q | '
            '{{text page=1 block=0 chars=0:3}}Q')
        write_json(self.root / 'working/book.json', book)
        revision = load_input(self.root / 'working')[2]
        accepted = (self.root / 'accepted/book.json').read_bytes()
        report = self.state.preview_source_cleanup({'expected_revision': revision})
        missing = [item for item in report['findings']
                   if item['element_id'] == 'first' and item['literal'] == 'Q']
        self.assertEqual(len(missing), 2)
        with self.assertRaisesRegex(ValueError, 'Stale'):
            self.state.accept_source_cleanup_exception({
                'expected_revision': 'old', 'finding_id': missing[0]['id'],
                'note': 'OCR text reads ADDO; PDF image reads ADDQ.',
                'source_text': 'ADDO', 'corrected_text': 'ADDQ'})
        self.state.accept_source_cleanup_exception({
            'expected_revision': revision, 'finding_id': missing[0]['id'],
            'note': 'OCR text reads ADDO; PDF image reads ADDQ.',
            'source_text': 'ADDO', 'corrected_text': 'ADDQ'})
        saved = read_json(self.root / 'working/book.json')
        self.assertEqual(saved['source_cleanup_exceptions'][0]['source_text'], 'ADDO')
        self.assertEqual(saved['source_cleanup_exceptions'][0]['corrected_text'], 'ADDQ')
        self.assertEqual(saved['chapters'][0]['elements'][0]['md_text'],
                         book['chapters'][0]['elements'][0]['md_text'])
        self.assertEqual((self.root / 'accepted/book.json').read_bytes(), accepted)
        revision = load_input(self.root / 'working')[2]
        remaining = [item for item in self.state.preview_source_cleanup(
            {'expected_revision': revision})['findings']
            if item['element_id'] == 'first' and item['literal'] == 'Q']
        self.assertEqual(len(remaining), 1)

        saved['chapters'][0]['elements'][0]['md_text'] = ' ' + saved['chapters'][0]['elements'][0]['md_text']
        write_json(self.root / 'working/book.json', saved)
        revision = load_input(self.root / 'working')[2]
        remaining = [item for item in self.state.preview_source_cleanup(
            {'expected_revision': revision})['findings']
            if item['element_id'] == 'first' and item['literal'] == 'Q']
        self.assertEqual(len(remaining), 1)

        saved['chapters'][0]['elements'][0]['md_text'] = saved['chapters'][0]['elements'][0]['md_text'].replace(
            '{{text page=1 block=0 chars=0:3}}Q |', '{{text page=1 block=0 chars=0:3}}R |')
        write_json(self.root / 'working/book.json', saved)
        revision = load_input(self.root / 'working')[2]
        findings = self.state.preview_source_cleanup({'expected_revision': revision})['findings']
        self.assertTrue(any(item['element_id'] == 'first' and item['literal'] == 'R'
                            for item in findings))

    def test_deterministic_cleanup_uses_reference_block_for_repeated_table_word(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [
                       {'block_id': 0, 'text': 'data elsewhere'},
                       {'block_id': 1, 'text': '#<data>\nOther'},
                       {'block_id': 2, 'text': 'data elsewhere'},
                       {'block_id': 3, 'text': 'data elsewhere'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=1 chars=8:13}} #&lt;data&gt;')
        findings = [item for item in preview(book, self.root / 'pdf-to-markdown')
                    if item['element_id'] == 'first']
        self.assertEqual([(item['status'], item.get('block'), item.get('chars')) for item in findings],
                         [('matched', 1, [2, 6])])

    def test_deterministic_cleanup_advances_through_repeated_words_in_one_block(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'prefix data, data, data'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=0 chars=0:7}}data, data')
        findings = [item for item in preview(book, self.root / 'pdf-to-markdown')
                    if item['element_id'] == 'first']
        self.assertEqual([(item['status'], item.get('chars')) for item in findings],
                         [('matched', [7, 12]), ('matched', [13, 17])])

    def test_deterministic_cleanup_binds_single_math_letters_beside_references(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'address n (n even)'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=0 chars=0:8}}$n$ ($n${{text page=1 block=0 chars=12:17}})')
        findings = [item for item in preview(book, self.root / 'pdf-to-markdown')
                    if item['element_id'] == 'first']
        self.assertEqual([(item['status'], item.get('chars')) for item in findings],
                         [('matched', [8, 9]), ('matched', [11, 12])])
        from review.source_cleanup import apply
        apply(book, findings, [item['id'] for item in findings])
        self.assertEqual(book['chapters'][0]['elements'][0]['md_text'],
                         '{{text page=1 block=0 chars=0:8}}'
                         '${{text page=1 block=0 chars=8:9}}$ '
                         '(${{text page=1 block=0 chars=11:12}}$'
                         '{{text page=1 block=0 chars=12:17}})')

    def test_deterministic_cleanup_uses_next_source_occurrence_for_repeated_letters(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'address n (n even)'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=0 chars=0:8}}$n$ ($n$)')
        findings = [item for item in preview(book, self.root / 'pdf-to-markdown')
                    if item['element_id'] == 'first']
        self.assertEqual([(item['status'], item.get('chars')) for item in findings],
                         [('matched', [8, 9]), ('matched', [11, 12])])

    def test_deterministic_cleanup_binds_letter_attached_to_referenced_word(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'ADDQ'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = '{{text page=1 block=0 chars=0:3}}Q'
        findings = [item for item in preview(book, self.root / 'pdf-to-markdown')
                    if item['element_id'] == 'first']
        self.assertEqual([(item['status'], item.get('chars')) for item in findings],
                         [('matched', [3, 4])])
        from review.source_cleanup import apply
        apply(book, findings, [findings[0]['id']])
        write_json(self.root / 'working/book.json', book)
        self.assertEqual(read_json(self.root / 'working/book.json')['chapters'][0]['elements'][0]['md_text'],
                         '{{text page=1 block=0 chars=0:4}}')

    def test_deterministic_cleanup_joins_source_ranges_across_one_space(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'AB CDQ'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=0 chars=0:2}}'
            ' {{text page=1 block=0 chars=3:5}}Q')
        findings = [item for item in preview(book, self.root / 'pdf-to-markdown')
                    if item['element_id'] == 'first']
        self.assertEqual([(item['status'], item.get('chars')) for item in findings],
                         [('matched', [5, 6])])
        from review.source_cleanup import apply
        apply(book, findings, [findings[0]['id']])
        write_json(self.root / 'working/book.json', book)
        self.assertEqual(read_json(self.root / 'working/book.json')['chapters'][0]['elements'][0]['md_text'],
                         '{{text page=1 block=0 chars=0:6}}')

    def test_deterministic_cleanup_preserves_html_and_rejects_stale_selection(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'LINE DRAW:'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0].update(
            type='table', text_format='html', table_format='html',
            md_text='<table><tr><td>LINE DRAW:.</td></tr></table>')
        write_json(self.root / 'working/book.json', book)
        revision = load_input(self.root / 'working')[2]
        report = self.state.preview_source_cleanup({'expected_revision': revision})
        match = next(item for item in report['findings'] if item['element_id'] == 'first')
        self.assertEqual(match['literal'], 'LINE DRAW:.')
        key = match['id']
        with self.assertRaisesRegex(ValueError, 'Stale edit'):
            self.state.apply_source_cleanup({'expected_revision': 'old', 'selections': [key]})
        self.state.apply_source_cleanup({'expected_revision': revision, 'selections': [key]})
        updated = load_input(self.root / 'working')[0]['chapters'][0]['elements'][0]
        self.assertIn('<table>', updated['md_text'])
        self.assertIn('{{text page=1 block=0 chars=0:10}}', updated['md_text'])

    def test_deterministic_cleanup_can_bind_chapter_title(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'Example'}]})
        report = self.state.preview_source_cleanup({'expected_revision': self.revision})
        title = next(item for item in report['findings'] if item['path'] == '/chapters/0/title')
        self.assertEqual(title['status'], 'matched')
        key = title['id']
        self.state.apply_source_cleanup({'expected_revision': self.revision, 'selections': [key]})
        self.assertEqual(load_input(self.root / 'working')[0]['chapters'][0]['title'],
                         '{{text page=1 block=0 chars=0:7}}')

    def test_deterministic_cleanup_rejects_changed_pdf_match(self):
        path = self.root / 'pdf-to-markdown/02_preprocess/page_0001.json'
        write_json(path, {'blocks': [{'block_id': 0, 'text': 'LINE DRAW:'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = 'LINE DRAW:.'
        write_json(self.root / 'working/book.json', book)
        revision = load_input(self.root / 'working')[2]
        report = self.state.preview_source_cleanup({'expected_revision': revision})
        match = next(item for item in report['findings'] if item['element_id'] == 'first')
        write_json(path, {'blocks': [{'block_id': 0, 'text': 'LINE DRAW:.'}]})
        with self.assertRaisesRegex(ValueError, 'current, unambiguous'):
            self.state.apply_source_cleanup({'expected_revision': revision,
                                             'selections': [match['id']]})

    def test_deterministic_cleanup_ignores_literal_subscript_notation(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'd15'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=0 chars=0:1}}₁₆,{{text page=1 block=0 chars=1:3}}₈')
        findings = preview(book, self.root / 'pdf-to-markdown')
        self.assertFalse(any(item['element_id'] == 'first' for item in findings))

    def test_deterministic_cleanup_does_not_offer_neighbor_page_for_one_character(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0002.json',
                   {'blocks': [{'block_id': 0, 'text': 'I 8'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = 'I'
        findings = preview(book, self.root / 'pdf-to-markdown')
        first = next(item for item in findings if item['element_id'] == 'first')
        self.assertEqual(first['status'], 'ambiguous')
        self.assertNotIn('reference', first)

    def test_deterministic_cleanup_prefers_source_adjacent_to_existing_reference(self):
        source = 'OUTPUT: AH = Line Status'
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'OUTPUT: other content'},
                               {'block_id': 1, 'text': source}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            'OUTPUT: {{text page=1 block=1 chars=8:' + str(len(source)) + '}}')
        findings = preview(book, self.root / 'pdf-to-markdown')
        first = next(item for item in findings if item['element_id'] == 'first')
        self.assertEqual((first['status'], first['block'], first['chars']),
                         ('matched', 1, [0, 7]))

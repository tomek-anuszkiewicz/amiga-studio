"""Check atomic Book Review text edits and source range preservation."""

import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools/bootstrap/book-to-markdown'))
from review.model import load_input, read_json, write_json
from review.service import ReviewState
from book_working_fixture import WorkingBookFixture


class ServiceTextEditTests(unittest.TestCase):
    def test_saved_working_edit_keeps_unmatched_letter_explicit_without_accepting_book(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_json(root / 'pdf-to-markdown/02_preprocess/page_0023.json',
                       {'blocks': [{'block_id': 6, 'text': 'ADDO'}]})
            book = {'toc': {'depth': 2}, 'chapters': [{'id': 'c', 'title': 'Example',
                'markdown_file': 'example.md', 'elements': [{'id': 'p', 'type': 'prose',
                'md_text': '{{text page=23 block=6 chars=0:4}}',
                'pdf_regions': [{'page': 23, 'bbox': [0, 0, 10, 10]}], 'role': None}]}]}
            write_json(root / 'working/book.json', book)
            write_json(root / 'accepted/book.json', book)
            accepted_before = (root / 'accepted/book.json').read_bytes()
            state = ReviewState(root)
            state.markdown({'id': 'p', 'expected_revision': load_input(root / 'working')[2],
                            'text': 'ADDQ'})
            saved = load_input(root / 'working')[0]['chapters'][0]['elements'][0]
            self.assertEqual(saved['resolved_md_text'], 'ADDQ')
            self.assertIn('chars=0:3', saved['md_text'])
            self.assertIn('{{accepted text="Q"}}', saved['md_text'])
            self.assertEqual(saved['source_differences'][0]['kind'], 'unanchored')
            self.assertEqual((root / 'accepted/book.json').read_bytes(), accepted_before)

    def test_merge_preserves_both_pages_ranges_and_boxes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            regions = [{'page': 1, 'bbox': [10, 20, 100, 40]}, {'page': 2, 'bbox': [15, 25, 110, 55]}]
            for page in (1, 2):
                write_json(root / f'pdf-to-markdown/02_preprocess/page_{page:04d}.json',
                           {'blocks': [{'block_id': 0, 'text': 'Same'}]})
            first = {'id': 'a', 'type': 'prose', 'md_text': '{{text page=1 block=0 chars=0:4}}', 'pdf_regions': [regions[0]], 'role': None}
            second = {'id': 'b', 'type': 'prose', 'md_text': '{{text page=2 block=0 chars=0:4}}', 'pdf_regions': regions, 'role': None}
            book = {'toc': {'depth': 2}, 'chapters': [{'id': 'c', 'title': 'Example', 'markdown_file': 'example.md', 'elements': [first, second]}]}
            write_json(root / 'working/book.json', book)
            write_json(root / 'accepted/book.json', book)
            accepted_before = (root / 'accepted/book.json').read_bytes()
            state = ReviewState(root)
            command = {'id': 'a', 'next_id': 'b', 'expected_revision': load_input(root / 'working')[2], 'text': '**Same**\nSame {edited}'}
            before = (root / 'working/book.json').read_bytes()
            for invalid in ({**command, 'next_id': 'wrong'}, {**command, 'text': ''}, {**command, 'expected_revision': 'stale'}):
                with self.assertRaises(ValueError):
                    state.merge(invalid)
                self.assertEqual((root / 'working/book.json').read_bytes(), before)
            state.merge(command)
            result = load_input(root / 'working')[0]['chapters'][0]['elements']
            self.assertEqual(len(result), 1)
            self.assertEqual(result[0]['id'], 'a')
            self.assertEqual(result[0]['resolved_md_text'], command['text'])
            self.assertEqual(result[0]['pdf_regions'], regions)
            self.assertIn('{{text page=1 block=0 chars=0:4}}', result[0]['md_text'])
            self.assertIn('{{text page=2 block=0 chars=0:4}}', result[0]['md_text'])
            self.assertEqual((root / 'accepted/book.json').read_bytes(), accepted_before)
            with self.assertRaisesRegex(ValueError, 'no next'):
                state.merge({**command, 'expected_revision': load_input(root / 'working')[2]})

    def test_markdown_and_split_are_atomic_and_reject_stale_edits(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write_json(root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                       {'blocks': [{'block_id': 0, 'text': 'Same Same'}]})
            element = {'id': 'p', 'type': 'prose', 'md_text': '{{text page=1 block=0 chars=0:9}}', 'pdf_regions': [], 'role': None}
            book = {'toc': {'depth': 2}, 'chapters': [{'id': 'c', 'title': 'Example', 'markdown_file': 'example.md', 'elements': [element]}]}
            write_json(root / 'working/book.json', book)
            state = ReviewState(root)
            command = {'id': 'p', 'expected_revision': load_input(root / 'working')[2]}
            before = (root / 'working/book.json').read_bytes()
            with self.assertRaises(ValueError):
                state.split({**command, 'first': 'Same ', 'second': ''})
            with self.assertRaises(OSError):
                state.markdown({**command, 'text': '![missing](assets/missing.png)'})
            self.assertEqual((root / 'working/book.json').read_bytes(), before)
            state.split({**command, 'first': 'Same ', 'second': 'Same'})
            split = load_input(root / 'working')[0]['chapters'][0]['elements']
            self.assertEqual(split[0]['md_text'], '{{text page=1 block=0 chars=0:5}}')
            self.assertEqual(split[1]['md_text'], '{{text page=1 block=0 chars=5:9}}')
            with self.assertRaisesRegex(ValueError, 'Stale'):
                state.markdown({**command, 'text': 'Old edit'})
            command['expected_revision'] = load_input(root / 'working')[2]
            state.markdown({**command, 'text': '### Same'})
            heading = load_input(root / 'working')[0]['chapters'][0]['elements'][0]
            self.assertEqual((heading['type'], heading['heading_level']), ('heading', 3))


class ReviewSourceSaveTests(WorkingBookFixture):
    def test_any_editor_save_joins_references_across_working(self):
        write_json(self.root / 'pdf-to-markdown/02_preprocess/page_0001.json',
                   {'blocks': [{'block_id': 0, 'text': 'AB CD'}]})
        book = read_json(self.root / 'working/book.json')
        book['chapters'][0]['elements'][0]['md_text'] = (
            '{{text page=1 block=0 chars=0:2}} {{text page=1 block=0 chars=3:5}}')
        book['chapters'][0]['elements'][1]['md_text'] = (
            '{{text page=1 block=0 chars=0:2}}{{text page=1 block=0 chars=3:5}}')
        write_json(self.root / 'working/book.json', book)
        self.assertEqual(read_json(self.root / 'working/book.json')['chapters'][0]['elements'][0]['md_text'],
                         '{{text page=1 block=0 chars=0:5}}')
        self.assertEqual(read_json(self.root / 'working/book.json')['chapters'][0]['elements'][1]['md_text'],
                         book['chapters'][0]['elements'][1]['md_text'])

        (self.root / 'working/book.json').write_text(json.dumps(book), encoding='utf-8')
        revision = load_input(self.root / 'working')[2]
        self.state.visibility({'id': 'second', 'visible': False, 'expected_revision': revision})
        saved = read_json(self.root / 'working/book.json')
        self.assertEqual(saved['chapters'][0]['elements'][0]['md_text'],
                         '{{text page=1 block=0 chars=0:5}}')
        self.assertEqual(saved['chapters'][0]['elements'][1]['md_text'],
                         book['chapters'][0]['elements'][1]['md_text'])
        self.assertFalse(saved['chapters'][0]['elements'][1]['visible'])
        self.assertEqual(read_json(self.root / 'accepted/book.json')['chapters'][0]['elements'][0]['md_text'],
                         'First part')

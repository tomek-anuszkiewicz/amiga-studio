"""Check how Book Review imports prepared pages and resolves source references."""

from pathlib import Path
import importlib.util
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools/bootstrap/book-to-markdown'))
from review.text_recipe import REFERENCE, resolve_template
from review.model import import_book, load_input, read_json, write_json


class BookImportTests(unittest.TestCase):
    def test_import_resolves_changed_pages_without_losing_unchanged_or_restoring_filtered_pages(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            workspace = root / 'pdf-to-markdown'
            write_json(workspace / 'stage_status.json',
                       {stage: {'status': 'success', 'page_ranges': '5'}
                        for stage in ('02', '04', '05', '06', '07', '08')})
            for number, text in enumerate(('One', 'Two', 'Three', 'Four', 'Five', 'Header'), 1):
                page_id = f'page_{number:04d}'
                source = 'NOTE Four' if number == 4 else text
                write_json(workspace / '02_preprocess' / f'{page_id}.json',
                           {'page': number, 'page_id': page_id,
                            'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]},
                            'blocks': [{'block_id': 0, 'text': source, 'bbox': [0, 0, 100, 10],
                                        'char_bboxes': [[0, 0, 100, 10]] * len(source)}]})
                segment = {'segment_id': f'{page_id}_seg_001', 'type': 'prose', 'role': None,
                           'bbox': [0, 0, 100, 10], 'md_text': text}
                segments = [segment]
                if number == 2:
                    segments.insert(0, {**segment, 'segment_id': f'{page_id}_header', 'type': 'header'})
                elif number == 4:
                    segments = [{**segment, 'type': 'callout', 'md_text': 'NOTE'},
                                {**segment, 'segment_id': f'{page_id}_seg_002', 'type': 'callout_text'}]
                elif number == 6:
                    segment['type'] = 'header'
                page = {'page': number, 'segments': segments}
                write_json(workspace / '03_page_conversion' / f'{page_id}_segments.json', page)
                if number == 3:
                    write_json(workspace / '05_transform_page_tables' / f'{page_id}_segments.json',
                               {**page, 'segments': [{**segment, 'md_text': '**Three**'}]})
            stages = Path(__file__).resolve().parents[4] / 'tools/bootstrap/pdf-to-markdown/stages'
            for name, script, operation in (
                    ('04_filter_page_content', 'filter_page_content.py', 'filter_page_content'),
                    ('07_repair_callouts', 'repair_callouts.py', 'repair_callouts')):
                spec = importlib.util.spec_from_file_location(operation, stages / name / script)
                module = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(module)
                getattr(module, operation)(workspace)
            self.assertEqual({path.name for path in (workspace / '04_filter_page_content').glob('*.json')},
                             {'page_0002_segments.json', 'page_0006_segments.json'})
            self.assertEqual(read_json(workspace / '04_filter_page_content/page_0006_segments.json')['segments'], [])
            self.assertEqual({path.name for path in (workspace / '07_repair_callouts').glob('*.json')},
                             {'page_0004_segments.json'})
            # Newer replacements must win over every older version of this page.
            page = read_json(workspace / '03_page_conversion/page_0005_segments.json')
            for stage_name, text in (('04_filter_page_content', '*Five*'),
                                     ('05_transform_page_tables', '**Five**'),
                                     ('07_repair_callouts', '`Five`'),
                                     ('08_proofreading', '_Five_')):
                write_json(workspace / stage_name / 'page_0005_segments.json',
                           {**page, 'segments': [{**page['segments'][0], 'md_text': text}]})
            imported = import_book(root)['chapters'][0]['elements']
            self.assertEqual([element['id'] for element in imported],
                             [f'page_{number:04d}_seg_001' for number in range(1, 6)])
            self.assertEqual([element['resolved_md_text'] for element in imported],
                             ['One', 'Two', '**Three**', '> [!NOTE] NOTE\n>\n> Four', '_Five_'])

    def test_import_preserves_prepared_markdown_without_literal_transcription(self):
        prepared = ['**Operation:** Source + Dest ination',
                    '```asm\nADD <ea>,Dn\nADD Dn,<ea>\n```',
                    '| X | N |\n|---|---|\n| * | * |', '\\*Word and long only', 'NOTE', 'Read carefully.']
        expected = ['**Operation:** Source + Destination'] + prepared[1:-2] + ['> [!NOTE] NOTE\n>\n> Read carefully.']
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            workspace = root / 'pdf-to-markdown'
            status = {s: {'status': 'success'} for s in ('02', '04', '05', '06', '07', '08')}
            # The last table refresh does not restrict the retained page collection.
            status['05']['page_ranges'] = '2'
            write_json(workspace / 'stage_status.json', status)
            source = 'Operation: Source + Dest ination\nADD <ea>,Dn\nADD Dn,<ea>\nX N\n* *\n*Word and long only\nNOTE\nRead carefully.\n'
            write_json(workspace / '02_preprocess/page_0001.json', {'page': 1, 'page_id': 'page_0001',
                'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]},
                'blocks': [{'block_id': 0, 'text': source, 'bbox': [0, 0, 100, 10],
                            'char_bboxes': [[0, 0, 100, 10]] * len(source)}]})
            segments = [{'segment_id': f'page_0001_seg_{i:03d}', 'type': kind, 'bbox': [0, 0, 100, 10],
                         'md_text': text, 'role': None} for i, (kind, text) in enumerate(zip(
                         ['prose', 'code_block', 'table', 'prose', 'callout', 'callout_text'], prepared), 1)]
            segments[2]['role'] = 'legend'
            segments[3]['role'] = 'footnote'
            write_json(workspace / '04_filter_page_content/page_0001_segments.json', {'page': 1, 'segments': segments})
            (workspace / '05_transform_page_tables').mkdir()
            stage_path = Path(__file__).resolve().parents[4] / 'tools/bootstrap/pdf-to-markdown/stages/07_repair_callouts/repair_callouts.py'
            spec = importlib.util.spec_from_file_location('repair_callouts', stage_path)
            stage = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(stage)
            stage.repair_callouts(workspace)
            final = read_json(workspace / '07_repair_callouts/page_0001_segments.json')
            final['segments'][0]['md_text'] = '**Operation:** Source + Destination'
            write_json(workspace / '08_proofreading/page_0001_segments.json', final)
            write_json(root / 'working/book.json', {'toc': {'depth': 3}, 'chapters': []})
            obsolete = ['working/old-chapter.md', 'working/assets/old.png',
                        'working/renders/old/document.html', 'accepted/book.json',
                        'accepted/assets/old.png', 'pdf/pages/page_9999.png']
            for relative in obsolete:
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text('obsolete output', encoding='utf-8')
            status_without_proofreading = dict(status)
            status_without_proofreading.pop('08')
            write_json(workspace / 'stage_status.json', status_without_proofreading)
            with self.assertRaisesRegex(ValueError, 'Preparation stage 08 is not successful'):
                import_book(root)
            self.assertTrue((root / 'working/book.json').exists())
            write_json(workspace / 'stage_status.json', status)
            imported = import_book(root)
            for relative in obsolete:
                self.assertFalse((root / relative).exists(), relative)
            self.assertFalse((root / 'accepted').exists())
            self.assertEqual(imported['toc'], {'depth': 2})
            self.assertTrue(imported['chapters'][0]['elements'][0]['visible'])
            self.assertEqual([e['resolved_md_text'] for e in imported['chapters'][0]['elements']], expected)
            self.assertEqual(imported['chapters'][0]['elements'][-1]['id'], 'page_0001_seg_005')
            self.assertEqual([e['role'] for e in imported['chapters'][0]['elements']],
                             [None, None, 'legend', 'footnote', None])
            raw = (root / 'working/book.json').read_text(encoding='utf-8')
            self.assertNotIn('Operation:', raw)
            self.assertNotIn('Word and long only', raw)
            self.assertTrue(all('{{text ' in e['md_text'] for e in imported['chapters'][0]['elements']))
            self.assertNotIn('{{markdown ', raw)
            loaded, _, _ = load_input(root / 'working')
            self.assertEqual([e['resolved_md_text'] for e in loaded['chapters'][0]['elements']], expected)
            page_data = {'page': 1, 'blocks': [{'block_id': 0, 'text': source.replace('Source', 'Target')}]}
            write_json(workspace / '02_preprocess/page_0001.json', page_data)
            updated, _, _ = load_input(root / 'working')
            self.assertEqual(updated['chapters'][0]['elements'][0]['resolved_md_text'], '**Operation:** Target + Destination')

    def test_import_anchors_letter_spaced_notes_sharing_one_source_block(self):
        first_source = ('n o t e Is A 5 0 0 a n d A 2 0 0 0 k e y b o a r d s '
                        'o n l y ( n u m e r i c p a d ) \n')
        second_source = ('n o t e 2: I n t e r n a t i o n a l k e y b o a r d s '
                         'o n l y (the s e k e y s a r e c u t o u t s o f t h e \n')
        continuation = ('l a r g e r k e y o n t h e U S A S C I I v e r s i o n . ) \n'
                        'T h e k e y t h a t g e n e r a t e s \n')
        ending = ('$ 3 0 is c u t o u t o f t h e l e f t s h i f t key. \n'
                  'K e y $ 2 B is c u t o u t o f \n'
                  'r e t u r n . \nT h e s e k e y s a r e l a b e l e d w i t h '
                  'c o u n t r y - s p e c i f i c m a r k i n g s , \n')
        first = 'note 1: A500 and A2000 keyboards only (numeric pad)'
        second = ('note 2: International keyboards only (these keys are cutouts of the larger '
                  'key on the US ASCII version.) The key that generates `$30` is cut out of '
                  'the left shift key. Key `$2B` is cut out of return. These keys are labeled '
                  'with country-specific markings.')
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            workspace = root / 'pdf-to-markdown'
            write_json(workspace / 'stage_status.json',
                       {stage: {'status': 'success'} for stage in ('02', '06', '07', '08')})
            blocks = [
                {'block_id': 15, 'text': first_source + second_source,
                 'bbox': [0, 0, 100, 30],
                 'char_bboxes': ([[0, 0, 100, 10]] * len(first_source) +
                                 [[0, 20, 100, 30]] * len(second_source))},
                {'block_id': 16, 'text': continuation, 'bbox': [0, 40, 100, 50],
                 'char_bboxes': [[0, 40, 100, 50]] * len(continuation)},
                {'block_id': 17, 'text': ending, 'bbox': [0, 60, 100, 70],
                 'char_bboxes': [[0, 60, 100, 70]] * len(ending)},
            ]
            write_json(workspace / '02_preprocess/page_0001.json',
                       {'page': 1, 'page_id': 'page_0001', 'blocks': blocks,
                        'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]}})
            segments = [
                {'segment_id': 'first', 'type': 'prose', 'role': 'footnote',
                 'bbox': [0, 0, 100, 10], 'md_text': first},
                {'segment_id': 'second', 'type': 'prose', 'role': 'footnote',
                 'bbox': [0, 20, 100, 70], 'md_text': second},
            ]
            write_json(workspace / '08_proofreading/page_0001_segments.json',
                       {'page': 1, 'page_id': 'page_0001', 'segments': segments})
            imported = import_book(root)
            elements = imported['chapters'][0]['elements']
            self.assertEqual([element['resolved_md_text'] for element in elements], [first, second])
            for element in elements:
                self.assertTrue(all(int(ref[1]) == 1 for ref in REFERENCE.finditer(element['md_text'])))
            self.assertIn('{{accepted text="1"}}', elements[0]['md_text'])
            self.assertIn('block=15 chars=', elements[0]['md_text'])
            self.assertIn('block=16 chars=', elements[1]['md_text'])
            self.assertIn('block=17 chars=', elements[1]['md_text'])
            self.assertEqual(resolve_template(elements[0]['md_text'], {1: blocks}), first)
            self.assertEqual(resolve_template(elements[1]['md_text'], {1: blocks}), second)

    def test_import_anchors_repeated_spaced_table_labels_in_source_order(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            workspace = root / 'pdf-to-markdown'
            write_json(workspace / 'stage_status.json',
                       {stage: {'status': 'success'} for stage in ('02', '06', '07', '08')})
            source = '| s p a r e | s p a r e | C U R S | C U R S | F 1 0 |\n'
            block = {'block_id': 0, 'text': source, 'bbox': [0, 0, 100, 10],
                     'char_bboxes': [[0, 0, 100, 10]] * len(source)}
            write_json(workspace / '02_preprocess/page_0001.json',
                       {'page': 1, 'page_id': 'page_0001', 'blocks': [block],
                        'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]}})
            target = '| spare | spare | CURS | CURS | F10 |'
            write_json(workspace / '08_proofreading/page_0001_segments.json',
                       {'page': 1, 'page_id': 'page_0001', 'segments': [
                           {'segment_id': 'table', 'type': 'table', 'role': None,
                            'bbox': [0, 0, 100, 10], 'md_text': target}]})
            element = import_book(root)['chapters'][0]['elements'][0]
            self.assertEqual(element['resolved_md_text'], target)
            self.assertNotIn('{{accepted text=', element['md_text'])
            self.assertEqual(resolve_template(element['md_text'], {1: [block]}), target)

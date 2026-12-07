"""Check exact source ranges, formatting and escapes in text recipes."""

from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / 'tools/bootstrap/book-to-markdown'))
from review.text_recipe import compile_region_template, edit_template, join_adjacent_references, slice_template, preserve_bold, resolve_template, source_differences, source_reference, source_span_with_spacing


class ReorderedReferenceTests(unittest.TestCase):
    def test_reordered_text_keeps_source_references(self):
        pages = {1: [{'block_id': 0, 'text': 'One'}, {'block_id': 1, 'text': 'Two'}]}
        template = '{{text page=1 block=0 chars=0:3}} {{text page=1 block=1 chars=0:3}}'
        result = edit_template(template, pages, 'Two One', allow_reorder=True)
        self.assertEqual(resolve_template(result, pages), 'Two One')
        self.assertIn('{{text page=1 block=1 chars=0:3}}', result)
        self.assertIn('{{text page=1 block=0 chars=0:3}}', result)


class TextRecipeTest(unittest.TestCase):
    def test_source_span_uses_case_for_case_only_changes(self):
        block = {'block_id': 2, 'text': 'bit EXAMPLE res LOAD nd'}
        pages = {93: [block]}
        for start, end, visible, mode in ((0, 3, 'BIT', 'upper'),
                                           (4, 11, 'example', 'lower'),
                                           (12, 15, 'RES', 'upper'),
                                           (16, 20, 'load', 'lower')):
            with self.subTest(visible=visible):
                template = source_span_with_spacing(93, block, start, end, visible)
                self.assertEqual(template, source_reference(93, 2, start, end, case=mode))
                self.assertEqual(resolve_template(template, pages), visible)
                self.assertEqual(source_differences(template, pages), [])
        substantive = source_span_with_spacing(93, block, 21, 23, 'AND')
        self.assertNotIn(' case=', substantive)
        self.assertTrue(source_differences(substantive, pages))
        for source, visible, mode in (('r e s', 'RES', 'upper'),
                                      ('L O A D', 'load', 'lower')):
            with self.subTest(source=source):
                spaced = {'block_id': 3, 'text': source}
                template = source_span_with_spacing(93, spaced, 0, len(source), visible)
                self.assertEqual(resolve_template(template, {93: [spaced]}), visible)
                self.assertEqual(source_differences(template, {93: [spaced]}), [])
                self.assertEqual(template.count(f' case="{mode}"'), len(visible))
                self.assertNotIn(' replace=', template)

    def test_case_reference_preserves_source_and_has_no_correction_marker(self):
        blocks = [{'block_id': 2, 'text': 'BIT example AND'}]
        pages = {93: blocks}
        lower = source_reference(93, 2, 0, 3, case='lower')
        upper = source_reference(93, 2, 4, 11, case='upper')
        narrowed = source_reference(93, 2, 13, 15, case='lower')
        template = f'{lower} {upper} {narrowed}'
        self.assertEqual(resolve_template(template, pages), 'bit EXAMPLE nd')
        self.assertEqual(source_differences(template, pages), [])
        self.assertEqual(slice_template(upper, 2, 5, pages),
                         source_reference(93, 2, 6, 9, case='upper'))
        self.assertEqual(resolve_template(slice_template(upper, 2, 5, pages), pages), 'AMP')
        self.assertEqual(resolve_template(edit_template(lower, pages, '**bit**'), pages),
                         '**bit**')
        adjacent = lower + source_reference(93, 2, 3, 4)
        self.assertEqual(join_adjacent_references(adjacent, Path('.')), adjacent)
        self.assertEqual(source_differences(
            source_reference(93, 2, 0, 3, (0, 3, 'bit')), pages)[0]['kind'],
            'correction')

    def test_case_reference_rejects_ambiguous_or_length_changing_transformations(self):
        pages = {1: [{'block_id': 0, 'text': 'Straße ΟΣ'}]}
        with self.assertRaises(ValueError):
            resolve_template(source_reference(1, 0, 0, 6, case='upper'), pages)
        with self.assertRaises(ValueError):
            resolve_template(source_reference(1, 0, 7, 9, case='lower'), pages)
        with self.assertRaises(ValueError):
            resolve_template('{{text page=1 block=0 chars=0:3 case="UPPER|LOWER"}}', pages)

    def test_source_overlay_ignores_paragraph_reflow_and_marks_only_ocr_character(self):
        source = 'A system implementation based on an 8-bit data bus reduces cost in comparison to 16-\nbit systems.'
        visible = 'A system implementation based on an 8-bit data bus reduces cost in comparison to 16-bit systems.'
        blocks = {1: [{'block_id': 0, 'text': source}]}
        template = source_reference(1, 0, 0, len(source), (0, len(source), visible))
        self.assertEqual(resolve_template(template, blocks), visible)
        self.assertEqual(source_differences(template, blocks), [])

        source = 'The MC68ECOOO and the New model.\n'
        visible = 'The MC68EC000 and the New model.'
        blocks = {1: [{'block_id': 0, 'text': source}]}
        template = source_reference(1, 0, 0, len(source), (0, len(source), visible))
        marks = source_differences(template, blocks)
        self.assertEqual([(mark['text'], mark['source_text']) for mark in marks], [('000', 'OOO')])

    def test_edit_and_split_preserve_unicode_ranges_and_repeated_source(self):
        pages = {1: [{'block_id': 0, 'text': 'Same 😀 Same 😀'}]}
        template = '{{text page=1 block=0 chars=0:13}}'
        edited = edit_template(template, pages, '**Same 😀** Same 😀 {manual}')
        self.assertEqual(resolve_template(edited, pages), '**Same 😀** Same 😀 {manual}')
        first = slice_template(edited, 0, 11)
        second = slice_template(edited, 11, len('**Same 😀** Same 😀 {manual}'))
        self.assertEqual(resolve_template(first, pages) + resolve_template(second, pages), '**Same 😀** Same 😀 {manual}')
        self.assertIn('chars=7:13', second)
        self.assertNotIn('chars=0:', second)

    def test_obsolete_prepared_reference_is_not_interpreted(self):
        with self.assertRaisesRegex(ValueError, 'Invalid text reference'):
            resolve_template('{{markdown stage=05 page=1 segment=page_0001_seg_001}}', {})

    def test_region_recipe_preserves_bold_without_replacing_pdf_text(self):
        text = 'Description: The size may be speciﬁed as word or\nlong.\n'
        blocks = [{'block_id': 12, 'text': text, 'bbox': [0, 0, 100, 10],
                   'char_bboxes': [[0, 0, 100, 10]] * len(text)}]
        page = {'blocks': blocks, 'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]}}
        template = compile_region_template(56, page, [0, 0, 100, 10],
            markdown='**Description:** The size may be specified as word or long.')
        resolved = resolve_template(template, {56: blocks})
        self.assertEqual(resolved, '**Description:**' + text[len('Description:'):])
        self.assertNotIn('Description', template)
        self.assertIn('chars=0:12', template)

    def test_bold_spans_cross_blocks_and_follow_matching_context(self):
        blocks = [{'block_id': 1, 'text': 'Same label. Bold\n'},
                  {'block_id': 2, 'text': 'across blocks. Same label.\n'}]
        source = source_reference(1, 1, 0, len(blocks[0]['text'])) + source_reference(1, 2, 0, len(blocks[1]['text']))
        template = preserve_bold(source, {1: blocks},
                                'Same label. **Bold across blocks.** __Same label.__')
        self.assertEqual(resolve_template(template, {1: blocks}),
                         'Same label. **Bold\nacross blocks.** **Same label.**\n')

    def test_adjacent_elements_split_a_shared_pdf_block(self):
        heading, prose = 'ADDA\nAdd Address\n', 'Effective Address field\n'
        text = heading + prose
        boxes = [[0, 0, 100, 10]] * len(heading) + [[0, 20, 100, 30]] * len(prose)
        blocks = [{'block_id': 8, 'text': text, 'bbox': [0, 0, 100, 30],
                   'char_bboxes': boxes}]
        page = {'blocks': blocks, 'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]}}
        results = [resolve_template(compile_region_template(57, page, box), {57: blocks})
                   for box in ([0, 0, 100, 15], [0, 15, 100, 35])]
        self.assertEqual(results, [heading, prose])
        self.assertEqual(''.join(results), text)

    def test_character_ranges_follow_raster_transform_and_column_boundary(self):
        blocks = [{'block_id': 0, 'text': 'AB\n', 'bbox': [0, 0, 20, 10],
                   'char_bboxes': [[0, 0, 10, 10], [10, 0, 20, 10], [10, 0, 20, 10]]}]
        page = {'blocks': blocks, 'raster': {'display_to_pixels': [2, 0, 0, 2, -3, -4]}}
        left = compile_region_template(1, page, [-3, -4, 17, 16])
        right = compile_region_template(1, page, [17, -4, 37, 16])
        self.assertEqual(resolve_template(left, {1: blocks}), 'A')
        self.assertEqual(resolve_template(right, {1: blocks}), 'B\n')
        del blocks[0]['char_bboxes']
        with self.assertRaisesRegex(ValueError, 'regenerate Stage 02'):
            compile_region_template(1, page, [-3, -4, 17, 16])

    def test_tight_region_preserves_trailing_space_and_newline(self):
        blocks = [{'block_id': 0, 'text': 'A \nB\n', 'bbox': [0, 0, 20, 30],
                   'char_bboxes': [[0, 0, 10, 10], [10, 0, 20, 10], [10, 0, 20, 10],
                                   [0, 20, 10, 30], [0, 20, 10, 30]]}]
        page = {'blocks': blocks, 'raster': {'display_to_pixels': [1, 0, 0, 1, 0, 0]}}
        template = compile_region_template(1, page, [0, 0, 10, 15])
        self.assertEqual(resolve_template(template, {1: blocks}), 'A \n')

    def test_source_and_literal_braces_are_never_executed(self):
        blocks = [{"block_id": 4, "text": r"PDF {{text page=9 block=0 chars=0:4}} {x} \\ end"}]
        template = source_reference(1, 4, 0, len(blocks[0]['text']))
        self.assertEqual(resolve_template(template, {1: blocks}), blocks[0]['text'])

    def test_multiple_blocks_preserve_ocr_and_whitespace_exactly(self):
        blocks = [{"block_id": 1, "text": "M68000 \n"},
                  {"block_id": 2, "text": "MC68HCOOO \nUser's Manual \n"}]
        template = ''.join(source_reference(3, block['block_id'], 0, len(block['text'])) for block in blocks)
        self.assertIn('block=1', template)
        self.assertIn('block=2', template)
        self.assertEqual(resolve_template(template, {3: blocks}), ''.join(b['text'] for b in blocks))
        self.assertEqual(template, '{{text page=3 block=1 chars=0:8}}{{text page=3 block=2 chars=0:26}}')

    def test_bad_reference(self):
        blocks = [{"block_id": 1, "text": "abc"}]
        with self.assertRaises(ValueError):
            resolve_template('{{text page=1 block=1 chars=0:9}}', {1: blocks})
        with self.assertRaises(ValueError):
            resolve_template('{{unknown}}', {1: blocks})


if __name__ == "__main__":
    unittest.main()

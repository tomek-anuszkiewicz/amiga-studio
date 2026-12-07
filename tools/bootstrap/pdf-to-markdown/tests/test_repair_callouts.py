"""Check preservation of PDF source regions and roles during callout repair."""

import json

from pdf_stage_fixtures import PdfStageFixture, stage_module


class CalloutRepairTests(PdfStageFixture):
    def test_callout_stage_preserves_final_page_data_and_source_regions(self):
        stage = stage_module('07_repair_callouts', 'repair_callouts')
        self.table_pages('04_filter_page_content')
        path = self.workspace / '04_filter_page_content/page_0064_segments.json'
        value = json.loads(path.read_text())
        value['segments'] += [
            {'segment_id': 'label', 'type': 'callout', 'md_text': '**NOTE**', 'bbox': [0, 1, 10, 3], 'role': None},
            {'segment_id': 'body', 'type': 'callout_text', 'md_text': 'First\n\nSecond', 'bbox': [0, 3, 10, 9], 'role': None},
            {'segment_id': 'orphan', 'type': 'callout_text', 'md_text': 'Keep me', 'bbox': [0, 9, 10, 10], 'role': None}]
        (self.workspace / '05_transform_page_tables').mkdir()
        replacement = self.workspace / '05_transform_page_tables' / path.name
        value['segments'][0].update(role='legend', table_format='markdown', md_text='| A |\n|---|\n| B |')
        replacement.write_text(json.dumps(value))
        stage.repair_callouts(self.workspace, pages=[64])
        output = self.workspace / '07_repair_callouts'
        self.assertEqual([p.name for p in output.iterdir()], [path.name])
        final = json.loads((output / path.name).read_text())
        self.assertEqual(final['segments'][0], value['segments'][0])
        callout = final['segments'][1]
        self.assertEqual(callout['segment_id'], 'label')
        self.assertEqual(callout['md_text'], '> [!NOTE] **NOTE**\n>\n> First\n> \n> Second')
        self.assertEqual(callout['bbox'], [0, 1, 10, 9])
        self.assertEqual(callout['pdf_regions'], [
            {'page': 64, 'bbox': [0, 1, 10, 3]}, {'page': 64, 'bbox': [0, 3, 10, 9]}])
        self.assertEqual(final['segments'][2], {**value['segments'][3], 'role': None})
        before = json.dumps(final)
        fixed, warnings = stage.repair_page(final)
        self.assertEqual(fixed, 0)
        self.assertEqual(len(warnings), 1)
        self.assertEqual(json.dumps(final), before)

    def test_callout_repair_does_not_discard_a_different_body_role(self):
        stage = stage_module('07_repair_callouts', 'repair_callouts')
        label = {'segment_id': 'label', 'type': 'callout', 'role': None,
                 'md_text': 'NOTE', 'bbox': [0, 0, 10, 2]}
        body = {'segment_id': 'body', 'type': 'callout_text', 'role': 'note',
                'md_text': 'Keep both roles', 'bbox': [0, 2, 10, 5]}
        page = {'page': 1, 'segments': [label, body]}
        fixed, warnings = stage.repair_page(page)
        self.assertEqual(fixed, 0)
        self.assertEqual(page['segments'], [label, body])
        self.assertIn('role differs', warnings[0])

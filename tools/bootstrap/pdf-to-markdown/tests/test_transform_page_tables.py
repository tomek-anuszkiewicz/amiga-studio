"""Check how PDF table conversion selects and writes pages."""

import json
from unittest.mock import patch

from pdf_stage_fixtures import PDF, PdfStageFixture, stage_module


class TableConversionTests(PdfStageFixture):
    def test_table_conversion_saves_only_changed_pages(self):
        stage = stage_module("05_transform_page_tables", "transform_page_tables")
        self.table_pages("04_filter_page_content")
        prose = self.workspace / "04_filter_page_content/page_0065_segments.json"
        prose.write_text(json.dumps({"page": 65, "segments": [{"type": "prose", "md_text": "Keep me", 'role': None}]}))
        (self.workspace / "02_preprocess/page_0065.json").write_text(json.dumps({"page": 65, "page_id": "page_0065"}))
        with patch.object(stage, "CodexClient") as client:
            client.return_value.__enter__.return_value.generate_json.side_effect = [
                {"format": "markdown", "md_text": "| A |\n| --- |\n| B |"},
                {"format": "unconverted", "md_text": ""}]
            stage.transform_tables(self.workspace, {"llm": {"concurrency": 1}})
        self.assertEqual([p.name for p in (self.workspace / stage.STAGE).glob("*_segments.json")],
                         ["page_0063_segments.json"])
        converted = json.loads((self.workspace / stage.STAGE / 'page_0063_segments.json').read_text())
        self.assertEqual(converted['segments'][0]['role'], 'legend')

    def test_table_conversion_requests_only_selected_page(self):
        stage = stage_module("05_transform_page_tables", "transform_page_tables")
        self.table_pages("04_filter_page_content")
        with patch.object(stage, "CodexClient") as client:
            transport = client.return_value.__enter__.return_value
            transport.generate_json.return_value = {
                "format": "html", "md_text": '<table><tr><td colspan="2">A</td></tr></table>'}
            stage.transform_tables(self.workspace, {"llm": {"concurrency": 1}, "input": {"pages": [63]}}, pages=[64])
        self.assertEqual(transport.generate_json.call_count, 1)
        output = self.workspace / stage.STAGE
        self.assertEqual([p.name for p in output.glob("*_segments.json")], ["page_0064_segments.json"])
        page = json.loads((output / "page_0064_segments.json").read_text())
        table = page["segments"][0]
        self.assertEqual(table["md_text"], transport.generate_json.return_value["md_text"])
        self.assertNotIn('schema', transport.generate_json.call_args.kwargs)
        self.assertEqual(transport.generate_json.call_args.args[0],
                         (PDF / 'stages/05_transform_page_tables/prompt.md').read_text(encoding='utf-8'))
        self.assertEqual(table["table_format"], "html")
        for key in ("table_rag_text", "table_group_segment_ids", "table_source_asset"):
            self.assertNotIn(key, table)
        self.assertFalse((output / "assets").exists())
        self.assertFalse(list(self.workspace.glob(".05-*")))

    def test_table_conversion_escapes_literal_pdf_angle_notation(self):
        stage = stage_module("05_transform_page_tables", "transform_page_tables")
        self.table_pages("04_filter_page_content")
        source = self.workspace / "02_preprocess/page_0064.json"
        page = json.loads(source.read_text())
        page['raster'] = {'display_to_pixels': [1, 0, 0, 1, 0, 0]}
        page['blocks'] = [{'block_id': 0, 'text': '#<data>', 'bbox': [0, 0, 10, 10]},
                          {'block_id': 1, 'text': '<br>', 'bbox': [20, 20, 30, 30]}]
        source.write_text(json.dumps(page))
        with patch.object(stage, "CodexClient") as client:
            client.return_value.__enter__.return_value.generate_json.return_value = {
                'format': 'markdown', 'md_text': '| Syntax |\n| --- |\n| #<data><br>EA=Dn |'}
            stage.transform_tables(self.workspace, {'llm': {'concurrency': 1}}, pages=[64])
        converted = json.loads((self.workspace / stage.STAGE / 'page_0064_segments.json').read_text())
        self.assertEqual(converted['segments'][0]['md_text'],
                         '| Syntax |\n| --- |\n| #&lt;data&gt;<br>EA=Dn |')

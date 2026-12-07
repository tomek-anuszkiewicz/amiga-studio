"""Check which PDF pages and editor roles the content filter preserves."""

import json
import sys
from unittest.mock import patch

from pdf_stage_fixtures import PdfStageFixture, stage_module


class ReviewSelectionTests(PdfStageFixture):
    def test_filter_preserves_editor_roles_on_selected_pages(self):
        stage = stage_module("04_filter_page_content", "filter_page_content")
        selected = self.workspace / "03_page_conversion/page_0064_segments.json"
        value = json.loads(selected.read_text())
        # Older dedicated roles must neither discard earlier prose nor whole pages.
        roles = ["cover", "toc_heading", "toc", "index_heading", "index",
                 "list_of_tables_heading", "list_of_tables",
                 "list_of_figures_heading", "list_of_figures"]
        retained = value["segments"] + [
            {"segment_id": f"s{index}", "type": role, "bbox": [0, 0, 10, 10], 'role': None}
            for index, role in enumerate(roles, 2)]
        value["segments"] = retained + [
            {"type": "header", "bbox": [0, 0, 10, 10], 'role': None},
            {"type": "footer", "bbox": [0, 0, 10, 10], 'role': None},
            {"type": "thumb_index", "bbox": [0, 0, 10, 10], 'role': None}]
        selected.write_text(json.dumps(value))
        # An unselected page remains outside the filter input.
        path = self.workspace / "03_page_conversion/page_0065_segments.json"
        path.write_text(json.dumps({"page": 65, "segments": [{"type": "toc_heading", 'role': None}]}))
        config_path = self.workspace / "config.yaml"
        config_path.write_text("input:\n  pages: [63]\n")
        with patch.object(sys, "argv", ["filter_page_content.py", "--workspace", str(self.workspace),
                                        "--config", str(config_path), "--page-ranges", "64"]):
            stage.main()
        output = self.workspace / "04_filter_page_content"
        self.assertEqual([p.name for p in output.iterdir()], ["page_0064_segments.json"])
        self.assertEqual(json.loads((output / selected.name).read_text())["segments"], retained)

"""Check the extracted text and object fields retained by PDF artifacts."""

from pathlib import Path
import json
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/pdf-to-markdown"))
ROOT = Path(__file__).resolve().parents[4]
from common.pdf_artifacts import read_json, write_json
from common.pdf_artifacts import compact_objects


class PdfArtifactIdentityTests(unittest.TestCase):
    def test_compact_artifacts_preserve_source_and_meaningful_fields(self):
        obj = {"type": "graphic", "bbox": [1, 2, 3, 4], "segment_id": "g",
               "continuation": False, "heading_level": None, "md_text": "",
               "rotation": 0,
               "metadata": {"rotation": 0, "other": "retained"}}
        meaningful = {**obj, "rotation": 90.5, "md_text": "Text", "heading_level": 2,
                      "continuation": True, "metadata": {"rotation": 15}}
        value = {"segments": [obj, meaningful, {**obj, "md_text": None}],
                 "blocks": [{"type": 0, "bbox": [0, 0, 1, 1], "text": "OCR"}]}
        before = json.dumps(value, ensure_ascii=False)
        compact = compact_objects(value)
        self.assertEqual(json.dumps(value, ensure_ascii=False), before)
        self.assertEqual(compact["segments"][0], {
            "type": "graphic", "bbox": [1, 2, 3, 4], "segment_id": "g",
            "metadata": {"other": "retained"}})
        self.assertEqual(compact["segments"][2], compact["segments"][0])
        self.assertEqual(compact["blocks"], value["blocks"])
        for key in ("rotation", "md_text", "heading_level", "continuation", "metadata"):
            self.assertEqual(compact["segments"][1][key], meaningful[key])

    def test_read_preserves_extracted_text_prompt_data(self):
        value = {"blocks": [{"type": 0, "bbox": [1, 2, 3, 4], "text": "Source"}]}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "page.json"
            path.write_text(json.dumps(value, ensure_ascii=False), encoding="utf-8")
            self.assertEqual(json.dumps(read_json(path), ensure_ascii=False),
                             json.dumps(value, ensure_ascii=False))

    def test_write_omits_explicit_object_defaults(self):
        value = {"segments": [{"type": "graphic", "bbox": [1, 2, 3, 4],
                              "continuation": False, "heading_level": None,
                              "md_text": "", "rotation": 0}]}
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "page.json"
            write_json(path, value)
            self.assertEqual(path.read_text(encoding="utf-8"),
                             json.dumps({"segments": [{"type": "graphic", "bbox": [1, 2, 3, 4]}]},
                                        indent=2, ensure_ascii=False))


if __name__ == "__main__":
    unittest.main()

"""Check exact inference stage keys in the PDF configuration."""

from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap"))
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tools/bootstrap/pdf-to-markdown"))
ROOT = Path(__file__).resolve().parents[4]
from common.pdf_config import load_config
from common.pdf_config import load_config as load_pdf_config


class PdfConfigurationTests(unittest.TestCase):
    def test_all_inference_stage_pairs_are_explicit(self):
        config = load_config(ROOT / "tools/bootstrap/pdf-to-markdown/config.yaml")
        self.assertEqual(set(config["llm"]["stages"]), {"03_page_conversion", "05_transform_page_tables",
                                                        "08_proofreading"})

    def test_pdf_configuration_is_parsed_without_html_validation(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "config.yaml"
            path.write_text("render: {dpi: 72}\nllm: {}\nllm: {extra: retained}\n")
            self.assertEqual(load_pdf_config(path)["llm"], {"extra": "retained"})


if __name__ == "__main__":
    unittest.main()
